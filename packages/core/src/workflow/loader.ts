export * as WorkflowLoader from "./loader.js"

import { existsSync, readdirSync } from "node:fs"
import path from "node:path"
import { pathToFileURL } from "node:url"
import type { Workflow } from "@supercode/schema/workflow"
import type { Loaded, Script } from "./api.js"
import { Ultra } from "./ultra.js"

const EXTENSIONS = /\.(ts|js|mjs)$/

export const builtin: readonly Loaded[] = [Ultra]

export interface Roots {
  readonly global: string
  readonly project: readonly string[]
}

/** A Session's roots: its directory, and the directory it was opened above when it has a subpath. */
export function roots(session: { readonly location: { readonly directory: string }; readonly subpath?: string }, global: string): Roots {
  const dir = session.location.directory
  const depth = session.subpath ? session.subpath.split("/").filter(Boolean).length : 0
  const root = depth ? path.resolve(dir, ...Array<string>(depth).fill("..")) : dir
  return { global, project: root === dir ? [dir] : [root, dir] }
}

function scan(directory: string, source: Workflow.Source) {
  const dir = path.join(directory, "workflows")
  if (!existsSync(dir)) return []
  return readdirSync(dir)
    .filter((file) => EXTENSIONS.test(file) && !file.endsWith(".d.ts"))
    .toSorted()
    .map((file) => ({ name: file.replace(EXTENSIONS, ""), source, path: path.join(dir, file) }))
}

/** Every workflow visible from the roots, later roots overriding earlier ones by name: built-in, global, project. */
export function list(roots: Roots): Workflow.Definition[] {
  const found = new Map<string, Workflow.Definition>()
  for (const item of builtin) found.set(item.name, { name: item.name, source: "builtin", description: item.description })
  for (const item of scan(roots.global, "global")) found.set(item.name, item)
  for (const root of roots.project)
    for (const item of scan(path.join(root, ".supercode"), "project")) found.set(item.name, item)
  return [...found.values()]
}

// `workflow("name", fn)` works in scripts without an import.
const define = (name: string, run: Script["run"], options?: { description?: string }) => ({
  name,
  run,
  ...options,
})
;(globalThis as { workflow?: typeof define }).workflow = define

export async function load(definition: Workflow.Definition): Promise<Loaded> {
  const found = builtin.find((item) => item.name === definition.name)
  if (!definition.path) {
    if (!found) throw new Error(`Unknown workflow: ${definition.name}`)
    return found
  }
  delete require.cache[definition.path]
  const module = (await import(pathToFileURL(definition.path).href)) as {
    default?: unknown
    description?: unknown
  }
  const value = module.default
  const script: Script | undefined =
    typeof value === "function"
      ? { run: value as Script["run"], ...(typeof module.description === "string" ? { description: module.description } : {}) }
      : value && typeof value === "object" && typeof (value as Script).run === "function"
        ? (value as Script)
        : undefined
  if (!script)
    throw new Error(
      `Workflow ${definition.path} must export a default function or { description, run }, or workflow(name, fn).`,
    )
  return { ...script, name: definition.name, source: definition.source, path: definition.path }
}
