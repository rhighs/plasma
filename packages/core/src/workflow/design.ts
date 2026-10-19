export * as WorkflowDesign from "./design.js"

import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs"
import path from "node:path"
import { Workflow } from "@supercode/schema/workflow"
import { Schema } from "effect"
import type { Context, TaskResult } from "./api.js"

export const SUFFIX = ".design.json"
export const MAX_REPAIRS = 5

const NAME = /^[a-zA-Z0-9][a-zA-Z0-9._-]*$/
const ID = /^[a-zA-Z0-9][a-zA-Z0-9_-]*$/

const parseJson = (text: string): unknown => {
  const body = /```(?:json)?\s*\n([\s\S]*?)```/.exec(text)?.[1] ?? text
  const start = body.search(/[[{]/)
  const end = Math.max(body.lastIndexOf("}"), body.lastIndexOf("]"))
  return Schema.decodeUnknownOption(Schema.fromJsonString(Schema.Unknown))(
    start >= 0 && end > start ? body.slice(start, end + 1) : "",
  ).pipe((opt) => (opt._tag === "Some" ? opt.value : undefined))
}

const decode = Schema.decodeUnknownOption(Workflow.Design)

export function validate(design: Workflow.Design): string[] {
  const roles = new Set(design.roles.map((r) => r.id))
  const ids = new Set(design.tasks.map((t) => t.id))
  const dupes = (items: readonly string[]) => items.filter((id, i) => items.indexOf(id) !== i)
  return [
    ...(NAME.test(design.name) ? [] : [`Workflow name "${design.name}" must be letters, digits, ".", "_" or "-"`]),
    ...(design.tasks.length === 0 ? ["Add at least one task"] : []),
    ...dupes(design.roles.map((r) => r.id)).map((id) => `Role id "${id}" is used more than once`),
    ...dupes(design.tasks.map((t) => t.id)).map((id) => `Task id "${id}" is used more than once`),
    ...design.tasks.flatMap((t) => [
      ...(ID.test(t.id) ? [] : [`Task id "${t.id}" must be letters, digits, "_" or "-"`]),
      ...(roles.has(t.role)
        ? []
        : [`Task "${t.id}" uses unknown role "${t.role}"; add the role or pick an existing one`]),
      ...t.dependsOn.flatMap((dep) =>
        dep === t.id
          ? [`Task "${t.id}" depends on itself`]
          : ids.has(dep)
            ? []
            : [`Task "${t.id}" depends on unknown task "${dep}"`],
      ),
      ...gateIssues(design, t),
    ]),
    ...cycle(design),
  ]
}

function gateIssues(design: Workflow.Design, task: Workflow.DesignTask): string[] {
  const gate = task.gate
  if (!gate) return []
  const reach = ancestors(design, task.id)
  return [
    ...(gate.kind === "review" && task.dependsOn.length === 0
      ? [`Review gate "${task.id}" needs at least one task to review; add it to dependsOn`]
      : []),
    ...(gate.repair
      ? [
          ...(gate.kind === "approval" ? [`Approval gate "${task.id}" cannot repair; a person decides`] : []),
          ...(!Number.isInteger(gate.repair.max) || gate.repair.max < 1 || gate.repair.max > MAX_REPAIRS
            ? [`Repair loop on "${task.id}" must run between 1 and ${MAX_REPAIRS} times, not ${gate.repair.max}`]
            : []),
          ...(reach.has(gate.repair.task)
            ? []
            : [`Repair target "${gate.repair.task}" must be a task that "${task.id}" depends on`]),
        ]
      : []),
  ]
}

function ancestors(design: Workflow.Design, id: string): Set<string> {
  const by = new Map(design.tasks.map((t) => [t.id, t]))
  const seen = new Set<string>()
  const walk = (cur: string) =>
    (by.get(cur)?.dependsOn ?? []).forEach((dep) => {
      if (seen.has(dep)) return
      seen.add(dep)
      walk(dep)
    })
  walk(id)
  return seen
}

function cycle(design: Workflow.Design): string[] {
  const by = new Map(design.tasks.map((t) => [t.id, t]))
  const state = new Map<string, "open" | "done">()
  const visit = (id: string, trail: string[]): string[] | undefined => {
    if (state.get(id) === "done") return undefined
    if (state.get(id) === "open") return [...trail.slice(trail.indexOf(id)), id]
    state.set(id, "open")
    const found = (by.get(id)?.dependsOn ?? [])
      .filter((dep) => dep !== id && by.has(dep))
      .reduce<string[] | undefined>((acc, dep) => acc ?? visit(dep, [...trail, id]), undefined)
    state.set(id, "done")
    return found
  }
  const found = design.tasks.reduce<string[] | undefined>((acc, t) => acc ?? visit(t.id, []), undefined)
  return found
    ? [`Dependencies form a loop (${found.join(" -> ")}); loops are only allowed as bounded repair on a gate`]
    : []
}

export function levels(design: Workflow.Design): Workflow.DesignTask[][] {
  const placed = new Set<string>()
  const out: Workflow.DesignTask[][] = []
  const rest = [...design.tasks]
  while (rest.length > 0) {
    const ready = rest.filter((t) => t.dependsOn.every((d) => placed.has(d)))
    if (ready.length === 0) break
    ready.forEach((t) => {
      placed.add(t.id)
      rest.splice(rest.indexOf(t), 1)
    })
    out.push(ready)
  }
  return out
}

type Outcome = { text: string; ok: boolean; findings: string[] }

const VERDICT = {
  type: "object",
  properties: { approved: { type: "boolean" }, findings: { type: "array", items: { type: "string" } } },
  required: ["approved", "findings"],
}

export async function run(ctx: Context, design: Workflow.Design): Promise<Record<string, string>> {
  const roles = new Map(design.roles.map((r) => [r.id, r]))
  const tasks = new Map(design.tasks.map((t) => [t.id, t]))
  const done = new Map<string, Outcome>()

  const compose = (task: Workflow.DesignTask, extra?: string) => {
    const role = roles.get(task.role)
    const deps = task.dependsOn.flatMap((id) => {
      const out = done.get(id)
      return out ? [`## ${tasks.get(id)?.title ?? id}\n${out.text}`] : []
    })
    return [
      role?.description ? `Role: ${role.name}. ${role.description}` : `Role: ${role?.name ?? task.role}`,
      ctx.input ? `Request: ${ctx.input}` : "",
      task.prompt,
      deps.length ? `Results of earlier tasks:\n${deps.join("\n\n")}` : "",
      extra ?? "",
    ]
      .filter(Boolean)
      .join("\n\n")
  }

  const agentOf = (task: Workflow.DesignTask) => {
    const agent = roles.get(task.role)?.agent
    return agent ? { agent } : {}
  }

  const work = async (task: Workflow.DesignTask, id: string, extra?: string): Promise<TaskResult> =>
    ctx.task({ id, title: task.title, prompt: compose(task, extra), ...agentOf(task) })

  const check = async (task: Workflow.DesignTask, id: string): Promise<Outcome> => {
    const gate = task.gate!
    if (gate.kind === "approval") {
      const ok = await ctx.approve({ id, title: task.title, message: task.prompt })
      return { ok, text: ok ? "approved" : "rejected", findings: ok ? [] : [`${task.title} was rejected`] }
    }
    if (gate.kind === "test") {
      const res = await ctx.verify({ id, commands: gate.commands?.length ? gate.commands : ctx.verifyCommands })
      const failed = res.checks.filter((c) => !c.ok).map((c) => `${c.command}\n${c.output}`)
      return { ok: res.ok, text: res.ok ? "tests passed" : failed.join("\n"), findings: failed }
    }
    const res = await ctx.task({
      id,
      title: task.title,
      ...agentOf(task),
      json: true,
      schema: VERDICT,
      prompt: compose(task, 'Reply with JSON: {"approved": boolean, "findings": string[]}.'),
    })
    const data = (res.data ?? {}) as { approved?: boolean; findings?: string[] }
    const findings = data.findings ?? []
    return {
      ok: data.approved === true,
      text: [data.approved ? "approved" : "changes requested", ...findings].join("\n"),
      findings,
    }
  }

  const runTask = async (task: Workflow.DesignTask): Promise<void> => {
    if (!task.gate) {
      const res = await work(task, task.id)
      done.set(task.id, { ok: true, text: res.text, findings: [] })
      return
    }
    const first = await check(task, task.id)
    const repair = task.gate.repair
    const final = await Array.from({ length: repair?.max ?? 0 }, (_, i) => i + 1).reduce(async (prev, attempt) => {
      const out = await prev
      if (out.ok || !repair) return out
      const target = tasks.get(repair.task)!
      const fixed = await work(
        target,
        `${target.id}:repair${attempt}`,
        `Fix these findings:\n${out.findings.join("\n")}`,
      )
      done.set(target.id, { ok: true, text: fixed.text, findings: [] })
      return check(task, `${task.id}:retry${attempt}`)
    }, Promise.resolve(first))
    done.set(task.id, final)
    if (!final.ok) ctx.fail(`${task.title} did not pass${repair ? ` after ${repair.max} repair attempts` : ""}`)
  }

  for (const [i, level] of levels(design).entries()) {
    ctx.phase(`Stage ${i + 1}`)
    await ctx.parallel(level.map((t) => () => runTask(t)))
  }
  return Object.fromEntries([...done].map(([id, out]) => [id, out.text]))
}

export function revisePrompt(current: Workflow.Design | undefined, instruction: string): string {
  return [
    "You design workflows for a coding agent runtime. Reply with one JSON object only, no prose.",
    'Shape: {"name": string, "description"?: string, "roles": [{"id","name","agent"?,"description"?}], "tasks": [{"id","title","prompt","role","dependsOn": [taskId],"gate"?: {"kind": "review"|"test"|"approval","commands"?: [string],"repair"?: {"task": taskId,"max": 1-5}}}]}.',
    "Rules: every task.role is a role id; dependsOn lists existing task ids and never forms a loop; a review gate needs dependsOn tasks to review; repair.task must be a task the gate depends on; repair loops are bounded by max.",
    "Use independent review tasks for independent reviewers and a test gate for verification.",
    current ? `Current workflow:\n${JSON.stringify(current, null, 2)}` : "There is no workflow yet; create one.",
    `Change requested: ${instruction}`,
  ].join("\n\n")
}

export type Parsed = { ok: true; design: Workflow.Design } | { ok: false; message: string }

export function parseRevision(text: string, base: { revision: number; source?: Workflow.Source }): Parsed {
  const value = parseJson(text)
  if (value === undefined || value === null || typeof value !== "object")
    return { ok: false, message: "The model reply was not a workflow definition; try rephrasing the change" }
  const found = decode({ ...value, revision: base.revision })
  if (found._tag === "None")
    return {
      ok: false,
      message: "The model reply did not match the workflow definition shape; try rephrasing the change",
    }
  const design: Workflow.Design = { ...found.value, ...(base.source ? { source: base.source } : {}) }
  const issues = validate(design)
  return issues.length ? { ok: false, message: issues.join("; ") } : { ok: true, design }
}

export function read(file: string, source: Workflow.Source): Workflow.Design | undefined {
  const found = decode(parseJson(readFileSync(file, "utf8")))
  return found._tag === "Some" ? { ...found.value, source } : undefined
}

export function list(dirs: readonly { dir: string; source: Workflow.Source }[]): Workflow.Design[] {
  const found = new Map<string, Workflow.Design>()
  dirs.forEach(({ dir, source }) => {
    if (!existsSync(dir)) return
    readdirSync(dir)
      .filter((file) => file.endsWith(SUFFIX))
      .toSorted()
      .forEach((file) => {
        const design = read(path.join(dir, file), source)
        if (design) found.set(design.name, design)
      })
  })
  return [...found.values()]
}

export function write(dir: string, design: Workflow.Design): string {
  mkdirSync(dir, { recursive: true })
  const target = path.join(dir, `${design.name}${SUFFIX}`)
  const { source: _source, ...saved } = design
  writeFileSync(target, JSON.stringify(saved, null, 2))
  return target
}
