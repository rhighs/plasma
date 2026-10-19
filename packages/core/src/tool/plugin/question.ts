export * as QuestionTool from "./question.js"

import type { Context } from "@supercode/plugin/effect/plugin"
import { ToolFailure } from "@supercode/ai"
import { Clock, Duration, Effect, Option, Schema } from "effect"
import { Form } from "../../form.js"
import { Permission } from "../../permission.js"
import { Question } from "@supercode/schema/question"

export const name = "question"

export const description = `Use this tool when you need to ask the user questions during execution. This allows you to:
1. Gather user preferences or requirements
2. Clarify ambiguous instructions
3. Get decisions on implementation choices as you work
4. Offer choices to the user about what direction to take.

Usage notes:
- Ask every open question in one call: the user answers all of them in a single submission
- A "Type your own answer" option is added automatically; don't include a separate option for free form answers, or set \`custom: false\` to restrict to the listed options
- Set \`required: true\` on questions that must be answered before the user can submit
- Set \`kind\` to confirm (yes/no), choice, multi or text (free text, no options); it is inferred when omitted
- Several questions in one call are shown as one form and submitted together
- Set \`expiresInSeconds\` only when an unanswered form should stop blocking you
- Set \`multiple: true\` to allow selecting more than one option
- If you recommend a specific option, make that the first option in the list and add "(Recommended)" at the end of the label`

export const Input = Question.Group

export const Output = Schema.Struct({
  answers: Schema.Array(Question.Answer),
})
export type Output = typeof Output.Type

export class CancelledError extends Schema.TaggedError<CancelledError>()("QuestionTool.CancelledError", {}) {
  override get message() {
    return "The user dismissed this question"
  }
}

export const toModelContent = (questions: ReadonlyArray<Question.Prompt>, answers: ReadonlyArray<Question.Answer>) => {
  const formatted = questions
    .map(
      (question, index) =>
        `"${question.question}"="${answers[index]?.length ? answers[index].join(", ") : "Unanswered"}"`,
    )
    .join(", ")
  return `User has answered your questions: ${formatted}. You can now continue with the user's answers in mind.`
}

export const Plugin = {
  id: "supercode.tool.question",
  effect: Effect.fn("QuestionTool.Plugin")(function* (ctx: Context) {
    const forms = yield* Form.Service
    const permission = yield* Permission.Service

    yield* ctx.tool
      .transform((editor) =>
        editor.add({
          name,
          options: { codemode: false },
          description,
          input: Input,
          output: Output,
          execute: (input, context) =>
            Effect.gen(function* () {
              yield* permission
                .assert({
                  action: "question",
                  resources: ["*"],
                  sessionID: context.sessionID,
                  agent: context.agent,
                  source: { type: "tool", messageID: context.messageID, id: context.id },
                })
                .pipe(Effect.mapError((error) => new ToolFailure({ message: "Permission denied: question", error })))
              const now = yield* Clock.currentTimeMillis
              const ttl = input.expiresInSeconds
              const ask = forms.ask({
                sessionID: context.sessionID,
                title: "Questions",
                metadata: {
                  kind: "question",
                  tool: { messageID: context.messageID, id: context.id },
                  ...(ttl === undefined ? {} : { expiresAt: now + ttl * 1000 }),
                },
                fields: [
                  Question.toField(input.questions[0], 0),
                  ...input.questions.slice(1).map((question, index) => Question.toField(question, index + 1)),
                ],
              })
              const state =
                ttl === undefined
                  ? yield* ask.pipe(Effect.orDie)
                  : yield* ask.pipe(
                      Effect.orDie,
                      Effect.timeoutOption(Duration.seconds(ttl)),
                      Effect.map((res) => (Option.isSome(res) ? res.value : undefined)),
                    )
              // Deliberate defect tunnel (see Permission.assert): a dismissal must dodge
              // leaf `mapError` blankets so it never becomes model-facing tool output; it
              // resurfaces as a typed failure at SessionModelRequest.executeTool.
              if (state?.status === "cancelled") return yield* Effect.die(new CancelledError())
              const output = {
                answers: input.questions.map((_, index): Question.Answer => {
                  const value = state?.status === "answered" ? state.answer[`q${index}`] : undefined
                  if (value === undefined) return []
                  if (typeof value === "object") return Array.from(value)
                  return [String(value)]
                }),
              }
              if (state === undefined)
                return {
                  output,
                  content: EXPIRED,
                  metadata: { answers: output.answers, status: "expired" as const },
                }
              return {
                output,
                content: toModelContent(input.questions, output.answers),
                metadata: { answers: output.answers, status: "answered" as const },
              }
            }),
        }),
      )
      .pipe(Effect.orDie)
  }),
}

const EXPIRED = "The questions expired without an answer. Proceed with your best judgment or ask again later."
