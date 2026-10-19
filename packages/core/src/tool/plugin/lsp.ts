export * as LspTool from "./lsp.js"

import type { Context } from "@supercode/plugin/effect/plugin"
import { ToolFailure } from "@supercode/ai"
import { Effect, Schema } from "effect"
import { FileAccess } from "../../file-access.js"
import { Lsp } from "../../lsp.js"

export const name = "lsp"

export const Input = Schema.Struct({
  op: Lsp.Operation.annotate({
    description:
      "definition: where the symbol at the position is defined. references: where it is used. symbols: outline of the file (position ignored).",
  }),
  path: Schema.String.annotate({ description: "File containing the symbol." }),
  line: Schema.Int.check(Schema.isGreaterThanOrEqualTo(1)).annotate({ description: "1-based line." }),
  character: Schema.Int.check(Schema.isGreaterThanOrEqualTo(1)).annotate({ description: "1-based column." }),
  revision: Schema.optionalKey(Schema.String).annotate({
    description: "Revision returned by a previous call; the call fails if the file changed since.",
  }),
})

export const Output = Schema.Struct({
  backend: Schema.Literals(["lsp", "text"]),
  semantic: Schema.Boolean,
  server: Schema.optionalKey(Schema.String),
  revision: Schema.String,
  reason: Schema.optionalKey(Schema.String),
  items: Schema.Array(
    Schema.Struct({
      path: Schema.String,
      line: Schema.Number,
      character: Schema.Number,
      name: Schema.optionalKey(Schema.String),
      text: Schema.optionalKey(Schema.String),
    }),
  ),
})

export const toModelContent = (res: typeof Output.Type) => {
  const head = res.semantic
    ? `Semantic result from ${res.server} (revision ${res.revision}), ${res.items.length} items`
    : `Text matches only, not semantically verified (revision ${res.revision}), ${res.items.length} items${res.reason ? `: ${res.reason}` : ""}`
  return [
    head,
    ...res.items.map((item) =>
      [`${item.path}:${item.line}:${item.character}`, item.name, item.text].filter(Boolean).join("  "),
    ),
  ].join("\n")
}

export const Plugin = {
  id: "supercode.tool.lsp",
  effect: Effect.fn("LspTool.Plugin")(function* (ctx: Context) {
    const lsp = yield* Lsp.Service
    const access = yield* FileAccess.Service

    yield* ctx.tool
      .transform((editor) =>
        editor.add({
          name,
          options: { codemode: false },
          description:
            "Semantic code navigation through the configured language server: go to definition, find references, or list file symbols. Falls back to labelled text matches when no server supports the operation. Pass the returned revision on later calls to detect stale files.",
          input: Input,
          output: Output,
          execute: (input, context) =>
            Effect.gen(function* () {
              const target = yield* access.authorizeRead(input.path, context)
              return yield* lsp.query({
                op: input.op,
                file: target.absolute,
                line: input.line,
                character: input.character,
                revision: input.revision,
              })
            }).pipe(
              Effect.map((res) => ({
                output: res,
                content: toModelContent(res),
                metadata: { backend: res.backend, semantic: res.semantic, items: res.items.length },
              })),
              Effect.mapError((err) =>
                err instanceof Lsp.StaleError || err instanceof Lsp.FileError
                  ? new ToolFailure({ message: err.message })
                  : new ToolFailure({ message: `Unable to query ${input.path}`, error: err }),
              ),
            ),
        }),
      )
      .pipe(Effect.orDie)
  }),
}
