export * as Question from "./question.js"

import { Schema } from "effect"
import { Form } from "./form.js"
import { optional } from "./schema.js"

const Option = Schema.Struct({
  label: Schema.String.annotate({ description: "Display text (1-5 words, concise)" }),
  description: Schema.String.annotate({ description: "Explanation of choice" }),
})

export const Kind = Schema.Literals(["confirm", "choice", "multi", "text"]).annotate({ identifier: "Question.Kind" })
export type Kind = typeof Kind.Type

const base = {
  question: Schema.String.annotate({ description: "Complete question" }),
  header: Schema.String.annotate({ description: "Very short label (max 30 chars)" }),
  options: Schema.Array(Option).annotate({ description: "Available choices" }),
  multiple: Schema.Boolean.pipe(optional).annotate({ description: "Allow selecting multiple choices" }),
  required: Schema.Boolean.pipe(optional).annotate({
    description: "The user must answer this question before submitting",
  }),
  custom: Schema.Boolean.pipe(optional).annotate({ description: "Allow a typed answer (default true)" }),
  kind: Kind.pipe(optional).annotate({
    description:
      "confirm: yes/no, options optional. choice: pick one. multi: pick several. text: free text, no options. Inferred from options and multiple when omitted",
  }),
}

export const Prompt = Schema.Struct(base).annotate({ identifier: "Question.Prompt" })
export interface Prompt extends Schema.Schema.Type<typeof Prompt> {}

export const Group = Schema.Struct({
  questions: Schema.Array(Prompt)
    .check(Schema.isNonEmpty())
    .annotate({ description: "Questions to ask. They are shown together and submitted atomically" }),
  expiresInSeconds: Schema.Number.check(Schema.isInt(), Schema.isGreaterThan(0)).pipe(optional).annotate({
    description: "Seconds until an unanswered form expires. Omit to wait until the user answers or dismisses",
  }),
}).annotate({ identifier: "Question.Group" })
export interface Group extends Schema.Schema.Type<typeof Group> {}

export const Answer = Schema.Array(Schema.String).annotate({ identifier: "Question.Answer" })
export type Answer = typeof Answer.Type

export const Status = Schema.Literals(["pending", "answered", "dismissed", "expired"]).annotate({
  identifier: "Question.Status",
})
export type Status = typeof Status.Type

export const kindOf = (prompt: Prompt): Kind => {
  if (prompt.kind) return prompt.kind
  if (prompt.multiple === true) return "multi"
  if (prompt.options.length === 0) return "text"
  return "choice"
}

export const toField = (prompt: Prompt, idx: number): Form.Field => {
  const kind = kindOf(prompt)
  return {
    key: `q${idx}`,
    title: prompt.header,
    description: prompt.question,
    type: kind === "multi" ? "multiselect" : "string",
    options:
      kind === "text" ? [] : kind === "confirm" && prompt.options.length === 0 ? YES_NO : prompt.options.map(toOption),
    custom: kind === "confirm" ? prompt.custom === true : prompt.custom !== false,
    ...(prompt.required ? { required: true } : {}),
  }
}

const YES_NO: ReadonlyArray<Form.Option> = [
  { value: "Yes", label: "Yes" },
  { value: "No", label: "No" },
]

const toOption = (opt: Prompt["options"][number]): Form.Option => ({
  value: opt.label,
  label: opt.label,
  description: opt.description,
})
