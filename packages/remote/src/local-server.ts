export * as LocalServer from "./local-server.js"

import { Supercode } from "@supercode/client"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { Effect, Schema } from "effect"

/**
 * Reads a snapshot of what the local Supercode server holds.
 *
 * The connector is a client of that server, exactly as the TUI is: it asks the
 * same HTTP surface and publishes the answer. Nothing here decides anything —
 * the machine stays the authority and the control plane's copy is a cache.
 *
 * The generated client types describe the *decoded* shape of a response, where
 * a timestamp is a `DateTime`. Over the wire it is epoch milliseconds, which is
 * what actually arrives, so the wire shapes are declared here and the response
 * is narrowed once, at this boundary.
 */
export class SnapshotError extends Schema.TaggedError<SnapshotError>()("RemoteSnapshotError", {
  message: Schema.String,
  cause: Schema.optional(Schema.Defect()),
}) {}

interface ProjectWire {
  readonly id: string
  readonly canonical: string
  readonly name?: string
  readonly vcs?: string
}

interface WorktreeWire {
  readonly directory: string
}

interface SessionWire {
  readonly id: string
  readonly parentID?: string
  readonly title?: string
  readonly outcome?: RemoteFrame.Session["outcome"]
  readonly time: { readonly updated: number; readonly idle?: number }
  readonly location: { readonly directory: string }
}

export interface Snapshot {
  readonly workspaces: ReadonlyArray<RemoteFrame.Workspace>
  readonly sessions: ReadonlyArray<RemoteFrame.Session>
}

/**
 * A workspace is a directory a session can run in, presented as a project with
 * its git worktrees. Directories are the identity: a session names one, and a
 * client resolves a session to a workspace by matching it, so the two halves of
 * this snapshot have to agree on the same key.
 */
export function workspacesFrom(
  projects: ReadonlyArray<ProjectWire>,
  worktreesByProject: ReadonlyMap<string, ReadonlyArray<WorktreeWire>>,
): ReadonlyArray<RemoteFrame.Workspace> {
  const entries: RemoteFrame.Workspace[] = []
  for (const project of projects) {
    entries.push({
      workspace_id: project.id,
      project_id: project.id,
      kind: "project",
      name: project.name ?? project.canonical.split("/").filter(Boolean).pop() ?? project.canonical,
      directory: project.canonical,
      ...(project.vcs === undefined ? {} : { vcs: project.vcs }),
    })
    for (const worktree of worktreesByProject.get(project.id) ?? []) {
      // The project root already describes itself; a worktree that repeats it is
      // the same directory under two names.
      if (worktree.directory === project.canonical) continue
      entries.push({
        workspace_id: `${project.id}:${worktree.directory}`,
        project_id: project.id,
        kind: "worktree",
        name: worktree.directory.split("/").filter(Boolean).pop() ?? worktree.directory,
        directory: worktree.directory,
        ...(project.vcs === undefined ? {} : { vcs: project.vcs }),
      })
    }
  }
  return entries
}

/**
 * A session with no recent idle marker is running. `time.idle` is recorded when
 * a run reaches a terminal transition, so a prompt after that pushes `updated`
 * past it — which is exactly "working again".
 */
export function sessionsFrom(
  sessions: ReadonlyArray<SessionWire>,
  workspaceByDirectory: ReadonlyMap<string, string>,
): ReadonlyArray<RemoteFrame.Session> {
  return sessions.map((session) => ({
    session_id: session.id,
    ...(workspaceByDirectory.get(session.location.directory) === undefined
      ? {}
      : { workspace_id: workspaceByDirectory.get(session.location.directory)! }),
    ...(session.parentID === undefined ? {} : { parent_id: session.parentID }),
    ...(session.title === undefined ? {} : { title: session.title }),
    ...(session.outcome === undefined ? {} : { outcome: session.outcome }),
    status: session.time.idle !== undefined && session.time.idle >= session.time.updated ? "idle" : "running",
    last_activity_at: session.time.updated,
  }))
}

export function directoryIndex(workspaces: ReadonlyArray<RemoteFrame.Workspace>): ReadonlyMap<string, string> {
  return new Map(workspaces.map((workspace) => [workspace.directory, workspace.workspace_id]))
}

export interface Options {
  readonly baseUrl: string
  readonly headers?: Record<string, string>
  readonly sessionLimit?: number
}

/**
 * The local server's live event stream.
 *
 * Volatile by contract: the endpoint has no cursor, a slow consumer overflows
 * and fails the stream, and events published while nobody is subscribed are
 * gone. The connector's pump is built around exactly that; this is only the
 * subscription, kept separately so the pump can be tested without a server.
 */
export interface Events {
  readonly subscribe: (options: {
    readonly signal: AbortSignal
    readonly onOversized: () => void
  }) => AsyncIterable<unknown>
}

export const events = (options: Options): Events => {
  const client = Supercode.make({ baseUrl: options.baseUrl, headers: options.headers })
  return { subscribe: (subscription) => client.event.subscribe(subscription) }
}

/** Fetches and maps one snapshot. A failure here is reported, not thrown over. */
export const read = (options: Options): Effect.Effect<Snapshot, SnapshotError> =>
  Effect.tryPromise({
    try: async () => {
      const client = Supercode.make({ baseUrl: options.baseUrl, headers: options.headers })
      const projects = (await client.project.list()) as unknown as ReadonlyArray<ProjectWire>
      const worktrees = new Map<string, ReadonlyArray<WorktreeWire>>(
        await Promise.all(
          projects.map(async (project) => {
            const list = (await client.worktree.list({ projectID: project.id })) as unknown as ReadonlyArray<WorktreeWire>
            return [project.id, list] as const
          }),
        ),
      )
      // The session list is location-scoped and defaults to the server
      // process's working directory, so asking once returns whatever that
      // directory happens to hold — usually nothing. The machine's sessions are
      // the union across its projects, so each is asked for by name.
      const limit = options.sessionLimit ?? 100
      const perProject = await Promise.all(
        projects.map(async (project) => {
          const response = (await client.session.list({
            directory: project.canonical,
            limit,
            order: "desc",
          })) as unknown as { data: ReadonlyArray<SessionWire> }
          return response.data
        }),
      )
      const byId = new Map<string, SessionWire>()
      for (const list of perProject) for (const session of list) byId.set(session.id, session)
      const sessions = Array.from(byId.values())
        .sort((left, right) => right.time.updated - left.time.updated)
        .slice(0, limit)

      const workspaces = workspacesFrom(projects, worktrees)
      return { workspaces, sessions: sessionsFrom(sessions, directoryIndex(workspaces)) } satisfies Snapshot
    },
    catch: (cause) => new SnapshotError({ message: "Could not read the local server", cause }),
  })
