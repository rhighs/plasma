import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type CreateTransport = Pick<SupercodeTransport, "projects" | "branches" | "createWorktree" | "setSetupCommand">

export type CreateContext = { projectID: string; canonical: string; setup: string; branches: string[] }

export type CreateForm = { branch: string; location: string; name: string; runSetup: boolean }

export async function loadCreateContext(t: CreateTransport, directory: string): Promise<CreateContext | undefined> {
  const project = (await t.projects()).find((p) => p.canonical === directory || p.sandboxes.includes(directory))
  if (!project) return undefined
  const branches = await t.branches(project.canonical).catch(() => [])
  return { projectID: project.id, canonical: project.canonical, setup: project.setup ?? "", branches }
}

export async function createWorktree(t: CreateTransport, ctx: CreateContext, form: CreateForm) {
  const location = form.location.trim()
  const name = form.name.trim()
  const dir = await t.createWorktree({
    projectID: ctx.projectID,
    from: ctx.canonical,
    ...(form.branch ? { branch: form.branch } : {}),
    ...(location ? { directory: location } : {}),
    ...(name ? { name } : {}),
    setup: ctx.setup.trim() !== "" && form.runSetup,
  })
  return { directory: dir, setupRan: ctx.setup.trim() !== "" && form.runSetup }
}
