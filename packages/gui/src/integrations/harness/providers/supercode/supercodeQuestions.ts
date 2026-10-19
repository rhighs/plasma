import {
  selectedAnswerLabels,
  type UserQuestion,
  type UserQuestionReply,
} from "../../../../features/sessions/model/userQuestion"
import type { SupercodeForm } from "./supercodeTransport"

export type FormAnswer = Record<string, string | string[]>

export const isQuestionForm = (form: SupercodeForm): boolean => form.metadata?.kind === "question"

export function questionsFromForm(form: SupercodeForm): UserQuestion[] {
  return form.fields.flatMap((field): UserQuestion[] => {
    if (field.type !== "string" && field.type !== "multiselect") return []
    return [
      {
        id: field.key,
        ...(field.title ? { header: field.title } : {}),
        prompt: field.description ?? field.title ?? field.key,
        multiSelect: field.type === "multiselect",
        allowCustom: field.custom === true,
        ...(field.required ? { required: true } : {}),
        options: (field.options ?? []).map((opt) => ({
          id: opt.value,
          label: opt.label,
          ...(opt.description ? { description: opt.description } : {}),
        })),
      },
    ]
  })
}

export function answerFromReply(
  questions: UserQuestion[],
  reply: Extract<UserQuestionReply, { kind: "answered" }>,
): FormAnswer {
  return Object.fromEntries(
    questions.flatMap((q): [string, string | string[]][] => {
      const vals = selectedAnswerLabels(q, reply).map((label) => q.options.find((o) => o.label === label)?.id ?? label)
      if (vals.length === 0) return []
      return [[q.id, q.multiSelect ? vals : vals[0]!]]
    }),
  )
}
