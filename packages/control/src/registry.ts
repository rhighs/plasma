export * as Registry from "./registry.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Context, Effect, Layer } from "effect"
import { Database } from "./db.js"

/**
 * The control plane's view of what each machine holds.
 *
 * Explicitly a cache. It is written from machine snapshots, read for listing,
 * and never consulted for authorization — the machine is the only authority on
 * what its workspaces and sessions are. A `revision` per machine lets a client
 * notice that its view is stale instead of silently merging.
 */
export interface WorkspaceRow {
  readonly workspace_id: string
  readonly project_id: string
  readonly kind: RemoteFrame.Workspace["kind"]
  readonly name: string
  readonly directory: string
  readonly vcs?: string
}

export interface SessionRow {
  readonly session_id: string
  readonly workspace_id?: string
  readonly parent_id?: string
  readonly title?: string
  readonly outcome?: RemoteFrame.Session["outcome"]
  readonly status: RemoteFrame.Session["status"]
  readonly last_activity_at: number
}

export interface Interface {
  readonly replaceWorkspaces: (
    machineID: string,
    revision: number,
    workspaces: ReadonlyArray<RemoteFrame.Workspace>,
  ) => Effect.Effect<void>
  readonly replaceSessions: (
    machineID: string,
    revision: number,
    sessions: ReadonlyArray<RemoteFrame.Session>,
  ) => Effect.Effect<void>
  readonly workspaces: (machineID: string) => Effect.Effect<ReadonlyArray<WorkspaceRow>>
  readonly sessions: (machineID: string, limit: number) => Effect.Effect<ReadonlyArray<SessionRow>>
  readonly revision: (machineID: string) => Effect.Effect<number>
  /** Drops everything for a machine. Called when it is unpaired. */
  readonly forget: (machineID: string) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Registry") {}

export function make(): Effect.Effect<Interface, never, Database.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service
    const now = () => Date.now()

    const bump = (machineID: string, revision: number) =>
      Effect.promise(
        () =>
          db.sql`
            UPDATE machine SET index_revision = GREATEST(index_revision, ${revision})
            WHERE id = ${machineID}
          `,
      ).pipe(Effect.orDie)

    const replaceWorkspaces: Interface["replaceWorkspaces"] = (machineID, revision, workspaces) =>
      Effect.gen(function* () {
        // Replace-all in one transaction: a snapshot that fails halfway must not
        // leave a half-updated view that looks authoritative.
        yield* Effect.promise(() =>
          db.sql.begin(async (tx) => {
            await tx`DELETE FROM workspace_index WHERE machine_id = ${machineID}`
            for (const workspace of workspaces) {
              await tx`
                INSERT INTO workspace_index
                  (machine_id, workspace_id, project_id, kind, name, directory, vcs, revision, updated_at)
                VALUES (
                  ${machineID}, ${workspace.workspace_id}, ${workspace.project_id}, ${workspace.kind},
                  ${workspace.name}, ${workspace.directory}, ${workspace.vcs ?? null}, ${revision}, ${now()}
                )
              `
            }
          }),
        ).pipe(Effect.orDie)
        yield* bump(machineID, revision)
      })

    const replaceSessions: Interface["replaceSessions"] = (machineID, revision, sessions) =>
      Effect.gen(function* () {
        yield* Effect.promise(() =>
          db.sql.begin(async (tx) => {
            await tx`DELETE FROM session_index WHERE machine_id = ${machineID}`
            for (const session of sessions) {
              await tx`
                INSERT INTO session_index
                  (machine_id, session_id, workspace_id, parent_id, title, outcome, status, last_activity_at, revision, updated_at)
                VALUES (
                  ${machineID}, ${session.session_id}, ${session.workspace_id ?? null}, ${session.parent_id ?? null},
                  ${session.title ?? null}, ${session.outcome ?? null}, ${session.status},
                  ${session.last_activity_at}, ${revision}, ${now()}
                )
              `
            }
          }),
        ).pipe(Effect.orDie)
        yield* bump(machineID, revision)
      })

    const workspaces: Interface["workspaces"] = (machineID) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () =>
            db.sql`
              SELECT workspace_id, project_id, kind, name, directory, vcs
              FROM workspace_index WHERE machine_id = ${machineID}
              ORDER BY project_id ASC, kind ASC, name ASC
            ` as Promise<
              ReadonlyArray<{
                workspace_id: string
                project_id: string
                kind: string
                name: string
                directory: string
                vcs: string | null
              }>
            >,
        ).pipe(Effect.orDie)) as ReadonlyArray<{
          workspace_id: string
          project_id: string
          kind: string
          name: string
          directory: string
          vcs: string | null
        }>
        return rows.map((row) => ({
          workspace_id: row.workspace_id,
          project_id: row.project_id,
          kind: row.kind as RemoteFrame.Workspace["kind"],
          name: row.name,
          directory: row.directory,
          ...(row.vcs === null ? {} : { vcs: row.vcs }),
        }))
      })

    const sessions: Interface["sessions"] = (machineID, limit) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () =>
            db.sql`
              SELECT session_id, workspace_id, parent_id, title, outcome, status, last_activity_at
              FROM session_index WHERE machine_id = ${machineID}
              ORDER BY last_activity_at DESC LIMIT ${limit}
            ` as Promise<
              ReadonlyArray<{
                session_id: string
                workspace_id: string | null
                parent_id: string | null
                title: string | null
                outcome: string | null
                status: string
                last_activity_at: unknown
              }>
            >,
        ).pipe(Effect.orDie)) as ReadonlyArray<{
          session_id: string
          workspace_id: string | null
          parent_id: string | null
          title: string | null
          outcome: string | null
          status: string
          last_activity_at: unknown
        }>
        return rows.map((row) => ({
          session_id: row.session_id,
          ...(row.workspace_id === null ? {} : { workspace_id: row.workspace_id }),
          ...(row.parent_id === null ? {} : { parent_id: row.parent_id }),
          ...(row.title === null ? {} : { title: row.title }),
          ...(row.outcome === null ? {} : { outcome: row.outcome as RemoteFrame.Session["outcome"] }),
          status: row.status as RemoteFrame.Session["status"],
          last_activity_at: Number(row.last_activity_at),
        }))
      })

    const revision: Interface["revision"] = (machineID) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () => db.sql`SELECT index_revision FROM machine WHERE id = ${machineID} LIMIT 1` as Promise<
            ReadonlyArray<{ index_revision: number }>
          >,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ index_revision: number }>
        // bigint arrives as a number or a string depending on magnitude.
        return Number(rows[0]?.index_revision ?? 0)
      })

    const forget: Interface["forget"] = (machineID) =>
      Effect.gen(function* () {
        // The foreign keys cascade on machine deletion, but unpairing revokes
        // rather than deletes, so the index is cleared explicitly.
        yield* Effect.promise(
          () =>
            db.sql.begin(async (tx) => {
              await tx`DELETE FROM workspace_index WHERE machine_id = ${machineID}`
              await tx`DELETE FROM session_index WHERE machine_id = ${machineID}`
            }),
        ).pipe(Effect.orDie)
      })

    return { replaceWorkspaces, replaceSessions, workspaces, sessions, revision, forget } satisfies Interface
  })
}

export const layer = Layer.effect(Service, make())
