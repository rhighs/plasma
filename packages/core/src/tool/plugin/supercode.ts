export * as SupercodeTools from "./supercode.js"

import { SystemPart, ToolFailure } from "@supercode/ai"
import type { Context } from "@supercode/plugin/effect/plugin"
import type { SessionHooks } from "@supercode/plugin/effect/session"
import { Model } from "@supercode/schema/model"
import { AbsolutePath } from "@supercode/schema/schema"
import { Session } from "@supercode/schema/session"
import { Effect, Schema } from "effect"
import { Session as Sessions } from "../../session.js"
import type { SessionMessage } from "../../session/message.js"

export const RenameInput = Schema.Struct({
  sessionID: Schema.optionalKey(Session.ID).annotate({ description: "Omit to rename the current session." }),
  title: Schema.String.check(Schema.isMinLength(1)).annotate({ description: "New session title." }),
})

const RenameOutput = Schema.Struct({ sessionID: Session.ID, title: Schema.String })

export const MoveInput = Schema.Struct({
  sessionID: Schema.optionalKey(Session.ID).annotate({ description: "Omit to move the current session." }),
  directory: AbsolutePath.check(Schema.isMinLength(1)).annotate({
    description: "Destination directory, relative to the target session's directory or absolute. Supports ~.",
  }),
})

const MoveOutput = Schema.Struct({ sessionID: Session.ID, directory: AbsolutePath })

export const ModelsInput = Schema.Struct({
  query: Schema.optionalKey(Schema.String).annotate({
    description: "Text to search for in model names and IDs.",
  }),
  provider: Schema.optionalKey(Schema.String).annotate({
    description: "Provider ID or name to filter by. Try your own provider first.",
  }),
  all: Schema.optionalKey(Schema.Boolean).annotate({
    description: "Include older versions of each model family. By default only the newest version is listed.",
  }),
  limit: Schema.optionalKey(Schema.Int.check(Schema.isBetween({ minimum: 1, maximum: 100 }))).annotate({
    description: "Maximum number of models to return. Defaults to 20.",
  }),
  offset: Schema.optionalKey(Schema.Int.check(Schema.isGreaterThanOrEqualTo(0))).annotate({
    description: "Number of models to skip, for paging through results.",
  }),
})

const ModelEntry = Schema.Struct({
  id: Schema.String.annotate({ description: "providerID/modelID" }),
  name: Schema.String,
  released: Model.Info.fields.time.fields.released.annotate({
    description: "Release date as a Unix timestamp in milliseconds, or 0 when unknown.",
  }),
  variants: Schema.Array(Model.VariantID),
  cost: Model.Info.fields.cost.annotate({ description: "Pricing in USD per million tokens." }),
  status: Model.Info.fields.status,
})

const ModelsOutput = Schema.Struct({
  providers: Schema.Array(
    Schema.Struct({
      id: Schema.String,
      name: Schema.String,
      models: Schema.Array(ModelEntry).annotate({ description: "Newest first." }),
    }),
  ).annotate({ description: "Matching models grouped by provider. Your own provider comes first." }),
  total: Schema.Int.annotate({ description: "Number of matching models across all pages." }),
  next: Schema.NullOr(Schema.Int).annotate({ description: "Offset of the next page, or null on the last page." }),
})

export const SessionListInput = Schema.Struct({})

const SessionEntry = Schema.Struct({
  id: Session.ID,
  parentID: Schema.NullOr(Session.ID),
  title: Schema.String,
  agent: Schema.NullOr(Schema.String),
  outcome: Schema.NullOr(Schema.String),
})

const SessionListOutput = Schema.Struct({ sessions: Schema.Array(SessionEntry) })

export const SessionReadInput = Schema.Struct({
  sessionID: Session.ID.annotate({ description: "A session in your own session tree, from session_list." }),
})

const SessionReadOutput = Schema.Struct({ sessionID: Session.ID, text: Schema.String, truncated: Schema.Boolean })

export const READ_LIMIT = 20_000
const READ_MESSAGES = 200

const transcript = (msg: SessionMessage.Info) => {
  if (msg.type === "user") return `user: ${msg.text}`
  if (msg.type === "synthetic") return `system: ${msg.text}`
  if (msg.type !== "assistant") return undefined
  const text = msg.content
    .flatMap((part) => (part.type === "text" ? [part.text] : part.type === "tool" ? [`[tool ${part.name}]`] : []))
    .join("\n")
  return text ? `assistant: ${text}` : undefined
}

export const Plugin = {
  id: "supercode.tools",
  effect: Effect.fn("SupercodeTools.Plugin")(function* (ctx: Context) {
    const sessions = yield* Sessions.Service

    const tree = Effect.fnUntraced(function* (sessionID: Session.ID) {
      let top = yield* sessions.get(sessionID)
      while (top.parentID) top = yield* sessions.get(top.parentID)
      const found: Session.Info[] = []
      const walk = (cur: Session.Info): Effect.Effect<void> =>
        Effect.gen(function* () {
          found.push(cur)
          const children = (yield* sessions.list({ parentID: cur.id, order: "asc" })).data
          yield* Effect.forEach(children, walk, { discard: true })
        })
      yield* walk(top)
      return found
    })
    const hook = (event: SessionHooks["context"]) =>
      Effect.sync(() => {
        event.system.push(
          SystemPart.make(
            "When you create a worktree outside the current working directory and intend to use it as your primary working directory, consider using `execute` to call `tools.supercode.session_move` and make the worktree the session's working directory.",
          ),
        )
      })
    yield* ctx.session.hook("context", hook)
    yield* ctx.session.hook("compaction", hook)
    yield* ctx.session.hook("generate", hook)
    yield* ctx.tool
      .transform((draft) => {
        draft.namespace({
          name: "supercode",
          description:
            "Tools for managing Supercode itself, such as working with sessions, searching the available models, and reading MCP resources.",
        })
        draft.add({
          name: "session_rename",
          description:
            "Rename a session, or omit sessionID to rename the current session. Use a short, specific title that summarizes the work being done.",
          input: RenameInput,
          output: RenameOutput,
          options: { namespace: "supercode", codemode: true },
          execute: (input, context) => {
            const sessionID = input.sessionID ?? context.sessionID
            const title = input.title.trim()
            if (!title) return Effect.fail(new ToolFailure({ message: "Session title must not be empty" }))
            return ctx.session.update({ sessionID, title }).pipe(
              Effect.as({
                output: { sessionID, title },
                content: `Renamed session ${sessionID} to ${title}.`,
              }),
              Effect.mapError((error) => new ToolFailure({ message: `Unable to rename session ${sessionID}`, error })),
            )
          },
        })
        draft.add({
          name: "session_move",
          description:
            "Move a session to another directory, or omit sessionID to move the current session. The current session moves at the next safe boundary; do not run destination-dependent tools in the same execute call.",
          input: MoveInput,
          output: MoveOutput,
          options: { namespace: "supercode", codemode: true, pinned: true },
          execute: (input, context) =>
            Effect.gen(function* () {
              const sessionID = input.sessionID ?? context.sessionID
              yield* ctx.session.move({
                sessionID,
                directory: input.directory,
                delivery: "steer",
              })
              return {
                output: { sessionID, directory: input.directory },
                content: `Moved session ${sessionID} to ${input.directory}.`,
              }
            }).pipe(
              Effect.mapError(
                (error) => new ToolFailure({ message: `Unable to move session to ${input.directory}`, error }),
              ),
            ),
        })
        draft.add({
          name: "session_list",
          description:
            "List your own session tree: the top-level session and every subagent, teammate and workflow session under it.",
          input: SessionListInput,
          output: SessionListOutput,
          options: { namespace: "supercode", codemode: true },
          execute: (_input, context) =>
            tree(context.sessionID).pipe(
              Effect.map((found) => ({
                output: {
                  sessions: found.map((item) => ({
                    id: item.id,
                    parentID: item.parentID ?? null,
                    title: item.title ?? "",
                    agent: item.agent ?? null,
                    outcome: item.outcome ?? null,
                  })),
                },
              })),
              Effect.mapError((error) => new ToolFailure({ message: "Unable to list sessions", error })),
            ),
        })
        draft.add({
          name: "session_read",
          description: `Read the transcript of a session in your own session tree as text: user, assistant and system messages with tool names. Capped at the latest ${READ_LIMIT} characters.`,
          input: SessionReadInput,
          output: SessionReadOutput,
          options: { namespace: "supercode", codemode: true },
          execute: (input, context) =>
            Effect.gen(function* () {
              if (!(yield* tree(context.sessionID)).some((item) => item.id === input.sessionID))
                return yield* new ToolFailure({ message: `Session ${input.sessionID} is not in your session tree` })
              const msgs = yield* sessions.messages({ sessionID: input.sessionID, order: "desc", limit: READ_MESSAGES })
              const full = msgs
                .toReversed()
                .flatMap((msg) => transcript(msg) ?? [])
                .join("\n\n")
              const truncated = full.length > READ_LIMIT || msgs.length === READ_MESSAGES
              const text = full.length > READ_LIMIT ? full.slice(-READ_LIMIT) : full
              return { output: { sessionID: input.sessionID, text, truncated } }
            }).pipe(
              Effect.mapError((error) =>
                error instanceof ToolFailure
                  ? error
                  : new ToolFailure({ message: `Unable to read session ${input.sessionID}`, error }),
              ),
            ),
        })
        draft.add({
          name: "models",
          description:
            "Search the models available to use. Use this to turn a model name the user mentions into an exact reference before running a subagent on it. Check your own provider first.",
          input: ModelsInput,
          output: ModelsOutput,
          options: { namespace: "supercode", codemode: true },
          execute: (input, context) =>
            Effect.gen(function* () {
              const offset = input.offset ?? 0
              const limit = input.limit ?? 20
              const own = (yield* ctx.session.get({ sessionID: context.sessionID })).model?.providerID
              const terms = input.query?.toLowerCase().split(/\s+/).filter(Boolean) ?? []
              const names = new Map((yield* ctx.provider.list()).data.map((provider) => [provider.id, provider.name]))
              const provider = input.provider?.toLowerCase()
              const matching = (yield* ctx.model.list()).data
                .filter(
                  (model) =>
                    provider === undefined ||
                    model.providerID.toLowerCase() === provider ||
                    names.get(model.providerID)?.toLowerCase() === provider,
                )
                .filter((model) => {
                  const text = `${model.providerID}/${model.id} ${model.name}`.toLowerCase()
                  return terms.every((term) => text.includes(term))
                })
                .toSorted(
                  (left, right) =>
                    Number(right.providerID === own) - Number(left.providerID === own) ||
                    left.providerID.localeCompare(right.providerID) ||
                    right.time.released - left.time.released,
                )
                .filter((model, index, sorted) => {
                  if (input.all || model.family === undefined) return true
                  return (
                    sorted.findIndex(
                      (other) => other.providerID === model.providerID && other.family === model.family,
                    ) === index
                  )
                })
              const page = matching.slice(offset, offset + limit)
              const providers = Array.from(new Set(page.map((model) => model.providerID))).map((id) => ({
                id,
                name: names.get(id) ?? id,
                models: page
                  .filter((model) => model.providerID === id)
                  .map((model) => ({
                    id: `${model.providerID}/${model.id}`,
                    name: model.name,
                    released: model.time.released,
                    variants: model.variants.map((variant) => variant.id),
                    cost: model.cost,
                    status: model.status,
                  })),
              }))
              return {
                output: {
                  providers,
                  total: matching.length,
                  next: offset + limit < matching.length ? offset + limit : null,
                },
              }
            }).pipe(Effect.mapError((error) => new ToolFailure({ message: "Unable to list models", error }))),
        })
      })
      .pipe(Effect.orDie)
  }),
}
