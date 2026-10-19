export * as CodeViewTool from "./code-view.js"

import type { Context } from "@supercode/plugin/effect/plugin"
import { ToolFailure } from "@supercode/ai"
import { CodeView } from "@supercode/schema/code-view"
import { createHash } from "node:crypto"
import { Deferred, Effect, Schema } from "effect"
import { Bus } from "../../bus.js"
import { FileAccess } from "../../file-access.js"

export const name = "code_view"

export const ACK_TIMEOUT = "3 seconds"

const isAck = Schema.is(CodeView.Event.Acked)

const Line = Schema.Int.check(Schema.isGreaterThanOrEqualTo(1))

export const Input = Schema.Struct({
  ops: Schema.Array(
    Schema.Union([
      Schema.Struct({
        action: Schema.Literal("open"),
        path: Schema.String.annotate({ description: "File to show in the connected client's code panel." }),
        line: Schema.optionalKey(Line).annotate({ description: "1-based first line to reveal and highlight." }),
        endLine: Schema.optionalKey(Line).annotate({ description: "1-based last line of the highlighted range." }),
        revision: Schema.optionalKey(Schema.String).annotate({
          description: "Revision from a previous lsp call; the whole batch is rejected if the file changed since.",
        }),
        placement: Schema.optionalKey(CodeView.Placement).annotate({
          description:
            "replace shows it in the current pane; split opens it beside the current pane to compare side by side.",
        }),
        focus: Schema.optionalKey(Schema.Boolean).annotate({
          description: "Ask the client to focus the pane. The client may refuse while the user is typing.",
        }),
      }),
      Schema.Struct({ action: Schema.Literal("close"), path: Schema.String }),
      Schema.Struct({
        action: Schema.Literal("restore"),
      }).annotate({ description: "Undo the previous agent layout change." }),
    ]),
  ).check(Schema.isMinLength(1)),
  reason: Schema.optionalKey(Schema.String).annotate({
    description: "Why this code is being shown; displayed to the user next to the panel.",
  }),
})

export const Output = Schema.Struct({
  commandID: Schema.String,
  delivery: Schema.Literals(["applied", "deferred", "rejected", "unacknowledged"]),
  reason: Schema.optionalKey(Schema.String),
  anchors: Schema.Array(CodeView.Anchor),
})

export const toModelContent = (res: typeof Output.Type) =>
  res.delivery === "unacknowledged"
    ? "The layout change was sent, but no connected client acknowledged it. Do not assume the user is seeing this code."
    : res.delivery === "applied"
      ? "A connected client applied the layout change."
      : `A connected client did not show the code (${res.delivery}${res.reason ? `: ${res.reason}` : ""}).`

export const Plugin = {
  id: "supercode.tool.code-view",
  effect: Effect.fn("CodeViewTool.Plugin")(function* (ctx: Context) {
    const bus = yield* Bus.Service
    const access = yield* FileAccess.Service

    yield* ctx.tool
      .transform((editor) =>
        editor.add({
          name,
          options: { codemode: false },
          description:
            "Open, arrange or close code in the user's right-hand code panel: show a file and highlighted range, split to compare files, or restore the previous layout. Batch related changes in one call. The result states whether a connected client acknowledged the change; the client may defer it when the user pinned the panel or is typing.",
          input: Input,
          output: Output,
          execute: (input, context) =>
            Effect.gen(function* () {
              const ops = yield* Effect.forEach(input.ops, (op) =>
                Effect.gen(function* () {
                  if (op.action === "restore") return { op, anchor: undefined }
                  const target = yield* access.authorizeRead(op.path, context)
                  if (op.action === "close")
                    return { op: { action: "close" as const, path: target.absolute }, anchor: undefined }
                  const text = yield* Effect.tryPromise({
                    try: () => Bun.file(target.absolute).text(),
                    catch: () => new ToolFailure({ message: `Unable to read ${op.path}` }),
                  })
                  const revision = createHash("sha256").update(text).digest("hex").slice(0, 16)
                  if (op.revision && op.revision !== revision)
                    return yield* new ToolFailure({
                      message: `${op.path} changed since revision ${op.revision} (now ${revision}); re-run the query`,
                    })
                  const anchor = {
                    path: target.absolute,
                    ...(op.line === undefined ? {} : { line: op.line }),
                    ...(op.endLine === undefined ? {} : { endLine: op.endLine }),
                    revision,
                  }
                  return {
                    op: {
                      action: "open" as const,
                      anchor,
                      ...(op.placement ? { placement: op.placement } : {}),
                      ...(op.focus === undefined ? {} : { focus: op.focus }),
                    },
                    anchor,
                  }
                }),
              )
              const commandID = `cv_${crypto.randomUUID()}`
              const ack = yield* Deferred.make<CodeView.Ack>()
              const unlisten = yield* bus.listen((event) =>
                isAck(event) && event.data.commandID === commandID
                  ? Deferred.succeed(ack, event.data).pipe(Effect.asVoid)
                  : Effect.void,
              )
              yield* bus.publish(CodeView.Event.Command, {
                commandID,
                sessionID: context.sessionID,
                ops: ops.map((item) => item.op),
                ...(input.reason ? { reason: input.reason } : {}),
              })
              const res = yield* Deferred.await(ack).pipe(Effect.timeoutOption(ACK_TIMEOUT), Effect.ensuring(unlisten))
              return {
                commandID,
                delivery: res._tag === "Some" ? res.value.outcome : ("unacknowledged" as const),
                ...(res._tag === "Some" && res.value.reason ? { reason: res.value.reason } : {}),
                anchors: ops.flatMap((item) => (item.anchor ? [item.anchor] : [])),
              }
            }).pipe(
              Effect.map((res) => ({
                output: res,
                content: toModelContent(res),
                metadata: { delivery: res.delivery, anchors: res.anchors.length },
              })),
              Effect.mapError((err) =>
                err instanceof ToolFailure
                  ? err
                  : new ToolFailure({ message: `Unable to show ${input.ops.length} ops`, error: err }),
              ),
            ),
        }),
      )
      .pipe(Effect.orDie)
  }),
}
