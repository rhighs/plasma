import { Project } from "@supercode/core/project"
import { RepoSet } from "@supercode/core/repo-set"
import { InvalidRequestError, ProjectNotFoundError } from "@supercode/protocol/errors"
import { RepoSetNotFoundError, RepoSetStartError } from "@supercode/protocol/groups/repo-set"
import { Effect } from "effect"
import { HttpApiBuilder, HttpApiSchema } from "effect/unstable/httpapi"
import { Api } from "../api"

export const RepoSetHandler = HttpApiBuilder.group(Api, "server.repoSet", (handlers) =>
  Effect.gen(function* () {
    const sets = yield* RepoSet.Service
    return handlers
      .handle("repoSet.list", () => sets.list())
      .handle("repoSet.create", (ctx) =>
        sets.create(ctx.payload).pipe(
          Effect.catchTag("RepoSet.InvalidMembersError", (err) =>
            Effect.fail(new InvalidRequestError({ message: err.message, field: "members" })),
          ),
          Effect.catchTag("Project.NotFoundError", missingProject),
        ),
      )
      .handle("repoSet.remove", (ctx) =>
        sets.remove(ctx.params.setID).pipe(missingSet, Effect.as(HttpApiSchema.NoContent.make())),
      )
      .handle("repoSet.start", (ctx) =>
        sets.start(ctx.payload).pipe(
          Effect.catchTag("RepoSet.NotFoundError", (err) =>
            Effect.fail(new RepoSetNotFoundError({ id: err.setID, message: `Repository set not found: ${err.setID}` })),
          ),
          Effect.catchTag("Project.NotFoundError", missingProject),
          Effect.catchTag("RepoSet.StartError", (err) =>
            Effect.fail(
              new RepoSetStartError({
                projectID: err.projectID,
                message: err.message,
                rolledBack: err.rolledBack,
                rollbackFailed: err.rollbackFailed,
              }),
            ),
          ),
        ),
      )
      .handle("repoSet.task.list", () => sets.tasks())
      .handle("repoSet.task.remove", (ctx) =>
        sets.removeTask(ctx.params.taskID).pipe(
          Effect.catchTag("RepoSet.TaskNotFoundError", (err) =>
            Effect.fail(
              new RepoSetNotFoundError({ id: err.taskID, message: `Repository task not found: ${err.taskID}` }),
            ),
          ),
          Effect.as(HttpApiSchema.NoContent.make()),
        ),
      )
  }),
)

function missingSet<A, R>(effect: Effect.Effect<A, RepoSet.NotFoundError, R>) {
  return effect.pipe(
    Effect.catchTag("RepoSet.NotFoundError", (err) =>
      Effect.fail(new RepoSetNotFoundError({ id: err.setID, message: `Repository set not found: ${err.setID}` })),
    ),
  )
}

function missingProject(err: Project.NotFoundError) {
  return Effect.fail(
    new ProjectNotFoundError({ projectID: err.projectID, message: `Project not found: ${err.projectID}` }),
  )
}
