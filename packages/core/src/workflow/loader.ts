export * as WorkflowLoader from "./loader.js"

import { existsSync, readdirSync } from "node:fs"
import path from "node:path"
import { pathToFileURL } from "node:url"
import type { Workflow } from "@plasma/schema/workflow"
import type { Loaded, Phase, Script, ScriptLoaded } from "./api.js"
import { WorkflowDesign } from "./design.js"
import { WorkflowScript } from "./script.js"
import { Ultra } from "./ultra.js"

const EXTENSIONS = /(\.design\.json|\.ts|\.js|\.mjs)$/

export const builtin: readonly Loaded[] = [Ultra]

export interface Roots {
  readonly global: string
  readonly project: readonly string[]
}

/** A Session's roots: its directory, and the directory it was opened above when it has a subpath. */
export function roots(
  session: { readonly location: { readonly directory: string }; readonly subpath?: string },
  global: string,
): Roots {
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
  for (const item of builtin)
    found.set(item.name, { name: item.name, source: "builtin", description: item.description })
  for (const item of scan(roots.global, "global")) found.set(item.name, item)
  for (const root of roots.project)
    for (const item of scan(path.join(root, ".plasma"), "project")) found.set(item.name, item)
  return [...found.values()]
}

// `workflow("name", fn)` works in scripts without an import or an export.
let defined: Script | undefined
const define = (name: string, run: Script["run"], opts?: { description?: string }) => {
  defined = { name, run, ...opts }
  return defined
}
;(globalThis as { workflow?: typeof define }).workflow = define

type Positioned = { message: string; position?: { file: string; line: number; column: number } | null }

/** Build errors keep their file position; an AggregateError lists every one. */
export function reason(cause: unknown): string {
  if (cause instanceof AggregateError && cause.errors.length) return cause.errors.map(reason).join("\n")
  if (cause && typeof cause === "object" && "position" in cause) {
    const err = cause as Positioned
    return err.position
      ? `${err.message} (${path.basename(err.position.file)}:${err.position.line}:${err.position.column})`
      : err.message
  }
  return cause instanceof Error ? cause.message : String(cause)
}

/** `meta` may declare the workflow's name, description and phases; entries may be strings or `{ title, detail }`. */
function metadata(value: unknown): { name?: string; description?: string; phases?: readonly Phase[] } {
  if (!value || typeof value !== "object") return {}
  const meta = value as { name?: unknown; description?: unknown; phases?: unknown }
  const phases = Array.isArray(meta.phases)
    ? meta.phases.flatMap((item): Phase[] => {
        if (typeof item === "string" && item.trim()) return [{ title: item.trim() }]
        if (!item || typeof item !== "object") return []
        const phase = item as { title?: unknown; detail?: unknown }
        if (typeof phase.title !== "string" || !phase.title.trim()) return []
        return [{ title: phase.title.trim(), ...(typeof phase.detail === "string" ? { detail: phase.detail } : {}) }]
      })
    : undefined
  return {
    ...(typeof meta.name === "string" && meta.name.trim() ? { name: meta.name.trim() } : {}),
    ...(typeof meta.description === "string" && meta.description.trim()
      ? { description: meta.description.trim() }
      : {}),
    ...(phases?.length ? { phases } : {}),
  }
}

export async function load(definition: Workflow.Definition): Promise<Loaded | ScriptLoaded> {
  const found = builtin.find((item) => item.name === definition.name)
  if (!definition.path) {
    if (!found) throw new Error(`Unknown workflow: ${definition.name}`)
    return found
  }
  if (definition.path.endsWith(WorkflowDesign.SUFFIX)) {
    const design = WorkflowDesign.read(definition.path, definition.source)
    if (!design) throw new Error(`Invalid workflow design: ${definition.path}`)
    const issues = WorkflowDesign.validate(design)
    if (issues.length) throw new Error(`Invalid workflow design ${definition.path}: ${issues.join("; ")}`)
    return {
      name: design.name,
      ...(design.description ? { description: design.description } : {}),
      phases: WorkflowDesign.levels(design).map((tasks, i) => ({
        title: `Stage ${i + 1}`,
        detail: tasks.map((t) => t.title).join(", "),
      })),
      run: (ctx) => WorkflowDesign.run(ctx, design),
      source: definition.source,
      path: definition.path,
    }
  }
  const text = await Bun.file(definition.path).text()
  if (WorkflowScript.isScript(text, definition.path)) {
    const script = WorkflowScript.parse(text)
    WorkflowScript.check(script.body)
    return {
      name: script.meta.name,
      description: script.meta.description,
      ...(script.meta.whenToUse ? { whenToUse: script.meta.whenToUse } : {}),
      ...(script.meta.phases ? { phases: script.meta.phases } : {}),
      source: definition.source,
      path: definition.path,
      script,
    }
  }
  const dir = path.dirname(definition.path) + path.sep
  for (const key of Object.keys(require.cache)) if (key.startsWith(dir)) delete require.cache[key]
  defined = undefined
  const module = (await import(pathToFileURL(definition.path).href).catch((cause: unknown) => {
    throw new Error(reason(cause))
  })) as {
    default?: unknown
    description?: unknown
    meta?: unknown
  }
  const value = module.default ?? defined
  const script: Script | undefined =
    typeof value === "function"
      ? {
          run: value as Script["run"],
          ...(typeof module.description === "string" ? { description: module.description } : {}),
        }
      : value && typeof value === "object" && typeof (value as Script).run === "function"
        ? (value as Script)
        : undefined
  if (!script)
    throw new Error(
      `Workflow ${definition.path} must export a default function or { description, run }, or workflow(name, fn).`,
    )
  const meta = metadata(module.meta)
  return {
    ...script,
    name: meta.name ?? definition.name,
    ...((meta.description ?? script.description) ? { description: meta.description ?? script.description } : {}),
    ...(meta.phases ? { phases: meta.phases } : {}),
    source: definition.source,
    path: definition.path,
  }
}
