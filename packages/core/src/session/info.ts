import { DateTime, Schema } from "effect"
import { Agent } from "@supercode/schema/agent"
import { Location } from "@supercode/schema/location"
import { Model } from "@supercode/schema/model"
import { Project } from "@supercode/schema/project"
import { Provider } from "@supercode/schema/provider"
import { AbsolutePath, RelativePath } from "../schema.js"
import { Workspace } from "@supercode/schema/workspace"
import { SessionSchema } from "./schema.js"
import type { SessionTable } from "./sql.js"
import { PersistedRevert } from "@supercode/schema/session-revert"
import { Money } from "@supercode/schema/money"
import { Task } from "@supercode/schema/task"
import type { Harness } from "@supercode/schema/harness"

const decodeRevert = Schema.decodeUnknownSync(PersistedRevert)

export function fromRow(
  row: typeof SessionTable.$inferSelect,
  harness?: { readonly provider: Harness.Provider },
): SessionSchema.Info {
  return SessionSchema.Info.make({
    id: SessionSchema.ID.make(row.id),
    executionKind: row.execution_kind,
    harness,
    projectID: Project.ID.make(row.project_id),
    title: row.title ?? undefined,
    parentID: row.parent_id ? SessionSchema.ID.make(row.parent_id) : undefined,
    fork:
      row.fork_session_id && row.fork_boundary
        ? {
            sessionID: SessionSchema.ID.make(row.fork_session_id),
            boundary: row.fork_boundary,
          }
        : undefined,
    agent: row.agent ? Agent.ID.make(row.agent) : undefined,
    model: row.model
      ? {
          id: Model.ID.make(row.model.id),
          providerID: Provider.ID.make(row.model.providerID),
          variant: Model.VariantID.make(row.model.variant ?? "default"),
        }
      : undefined,
    cost: Money.USD.make(row.cost),
    tokens: {
      input: row.tokens_input,
      output: row.tokens_output,
      reasoning: row.tokens_reasoning,
      cache: {
        read: row.tokens_cache_read,
        write: row.tokens_cache_write,
      },
    },
    location: Location.Ref.make({
      directory: AbsolutePath.make(row.directory),
      workspaceID: row.workspace_id ? Workspace.ID.make(row.workspace_id) : undefined,
    }),
    subpath: row.path ? RelativePath.make(row.path) : undefined,
    metadata: row.metadata ?? undefined,
    resume:
      row.resume_requester_id && row.resume_task_id
        ? {
            requesterID: SessionSchema.ID.make(row.resume_requester_id),
            taskID: Task.ID.make(row.resume_task_id),
          }
        : undefined,
    permissions: row.permission ?? undefined,
    revert: row.revert ? decodeRevert(row.revert) : undefined,
    outcome: row.idle_outcome ?? undefined,
    time: {
      created: DateTime.makeUnsafe(row.time_created),
      updated: DateTime.makeUnsafe(row.time_updated),
      idle: row.time_idle === null ? undefined : DateTime.makeUnsafe(row.time_idle),
      viewed: row.time_viewed === null ? undefined : DateTime.makeUnsafe(row.time_viewed),
      archived: row.time_archived ? DateTime.makeUnsafe(row.time_archived) : undefined,
    },
  })
}
