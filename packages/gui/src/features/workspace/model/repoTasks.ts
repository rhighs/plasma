import type {
  SupercodeRepoTask,
  SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type RepoTransport = Pick<
  SupercodeTransport,
  | "projects"
  | "repoSets"
  | "createRepoSet"
  | "removeRepoSet"
  | "startRepoTask"
  | "repoTasks"
  | "removeRepoTask"
  | "changes"
>

export type RepoStatus = {
  projectID: string
  name: string
  directory: string
  branch?: string
  files: string[] | null
}

export type TaskView = { id: string; setID: string; name: string; repos: RepoStatus[] }

export type StartOutcome =
  | { kind: "started"; task: SupercodeRepoTask }
  | { kind: "failed"; name: string; message: string; rolledBack: string[]; rollbackFailed: string[] }

export async function loadRepoTasks(t: RepoTransport) {
  const [projects, sets, tasks] = await Promise.all([t.projects(), t.repoSets(), t.repoTasks()])
  const names = new Map(projects.map((p) => [p.id, p.name ?? base(p.canonical)]))
  const views = await Promise.all(
    tasks.map(
      async (task): Promise<TaskView> => ({
        id: task.id,
        setID: task.setID,
        name: task.name,
        repos: await Promise.all(
          task.members.map(async (m) => ({
            projectID: m.projectID,
            name: names.get(m.projectID) ?? m.projectID,
            directory: m.directory,
            ...(m.branch ? { branch: m.branch } : {}),
            files: await t.changes(m.directory).catch(() => null),
          })),
        ),
      }),
    ),
  )
  return { projects, sets, tasks: views }
}

export async function startRepoTask(
  t: RepoTransport,
  setID: string,
  name?: string,
  setup?: boolean,
): Promise<StartOutcome> {
  const res = await t.startRepoTask({ setID, ...(name ? { name } : {}), ...(setup ? { setup: true } : {}) })
  if (res.kind === "started") return res
  const projects = await t.projects()
  const project = projects.find((p) => p.id === res.projectID)
  return {
    kind: "failed",
    name: project?.name ?? (project ? base(project.canonical) : res.projectID),
    message: res.message,
    rolledBack: res.rolledBack,
    rollbackFailed: res.rollbackFailed,
  }
}

function base(dir: string) {
  return dir.split(/[\\/]/).filter(Boolean).at(-1) ?? dir
}
