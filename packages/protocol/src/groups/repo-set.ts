import { RepoSet } from "@supercode/schema/repo-set"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, HttpApiSchema, OpenApi } from "effect/unstable/httpapi"
import { InvalidRequestError, ProjectNotFoundError } from "../errors.js"

const root = "/api/repo-set"

export class RepoSetNotFoundError extends Schema.TaggedError<RepoSetNotFoundError>()(
  "RepoSetNotFoundError",
  { id: Schema.String, message: Schema.String },
  { httpApiStatus: 404 },
) {}

export class RepoSetStartError extends Schema.TaggedError<RepoSetStartError>()(
  "RepoSetStartError",
  {
    projectID: Schema.String,
    message: Schema.String,
    rolledBack: Schema.Array(Schema.String),
    rollbackFailed: Schema.Array(Schema.String),
  },
  { httpApiStatus: 400 },
) {}

const TaskParams = { taskID: RepoSet.TaskID }

export const RepoSetGroup = HttpApiGroup.make("server.repoSet")
  .add(
    HttpApiEndpoint.get("repoSet.list", root, {
      success: Schema.Array(RepoSet.Info),
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "repoSet.list",
        summary: "List repository sets",
        description: "List saved repository sets that can be started as one task workspace.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("repoSet.create", root, {
      payload: RepoSet.CreateInput,
      success: RepoSet.Info,
      error: [InvalidRequestError, ProjectNotFoundError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "repoSet.create",
        summary: "Create repository set",
        description:
          "Save a named set of known projects, each with an optional branch. A project may appear only once in a set.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.delete("repoSet.remove", `${root}/:setID`, {
      params: { setID: RepoSet.ID },
      success: HttpApiSchema.NoContent,
      error: RepoSetNotFoundError,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "repoSet.remove",
        summary: "Remove repository set",
        description: "Delete a saved repository set. Started tasks and their worktrees are kept.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("repoSet.start", `${root}/start`, {
      payload: RepoSet.StartInput,
      success: RepoSet.Task,
      error: [RepoSetStartError, RepoSetNotFoundError, ProjectNotFoundError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "repoSet.start",
        summary: "Start repository task",
        description:
          "Create one worktree per member of the set on this host and record the task. If any member fails, worktrees created so far are removed and the failure reports what was rolled back.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("repoSet.task.list", `${root}/task`, {
      success: Schema.Array(RepoSet.Task),
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "repoSet.task.list",
        summary: "List repository tasks",
        description: "List started repository tasks with the worktree directory of each member.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.delete("repoSet.task.remove", `${root}/task/:taskID`, {
      params: TaskParams,
      success: HttpApiSchema.NoContent,
      error: RepoSetNotFoundError,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "repoSet.task.remove",
        summary: "Forget repository task",
        description: "Forget the task grouping. Member worktrees are kept; remove them through the worktree routes.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "repoSet", description: "Repository set and task workspace routes." }))
