export type QuestionDraft = {
  step: number
  answers: Record<string, string[]>
  custom: Record<string, string>
}

const PREFIX = "supercode:question-draft:"
const mem = new Map<string, QuestionDraft>()

export function loadQuestionDraft(key: string | undefined): QuestionDraft | undefined {
  if (!key) return undefined
  const hit = mem.get(key)
  if (hit) return hit
  try {
    const raw = localStorage.getItem(PREFIX + key)
    if (!raw) return undefined
    const val = JSON.parse(raw) as QuestionDraft
    mem.set(key, val)
    return val
  } catch {
    return undefined
  }
}

export function saveQuestionDraft(key: string | undefined, draft: QuestionDraft) {
  if (!key) return
  mem.set(key, draft)
  try {
    localStorage.setItem(PREFIX + key, JSON.stringify(draft))
  } catch {
    return
  }
}

export function clearQuestionDraft(key: string | undefined) {
  if (!key) return
  mem.delete(key)
  try {
    localStorage.removeItem(PREFIX + key)
  } catch {
    return
  }
}
