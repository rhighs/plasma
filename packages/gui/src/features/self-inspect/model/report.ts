import type { ReportEnduranceInput } from "@supercode/client"
import { redact } from "./inspect"

export type ReportForm = {
  title: string
  expected: string
  actual: string
  steps: string
  server: string
  board: string
}

export type ReportDraft = ReportForm & { key: string }

export type ReportRequest = Omit<ReportEnduranceInput, "location">

export const EMPTY_FORM: ReportForm = { title: "", expected: "", actual: "", steps: "", server: "", board: "" }

const FIELD_MAX = 4000
const TITLE_MAX = 200

export function newDraft(): ReportDraft {
  return { ...EMPTY_FORM, key: crypto.randomUUID() }
}

export function ready(form: ReportForm, hasLive: boolean): boolean {
  return hasLive && !!form.title.trim() && !!form.server && !!form.board.trim()
}

export function request(draft: ReportDraft, evidence: unknown): ReportRequest {
  return {
    confirm: true,
    server: draft.server,
    board: draft.board.trim(),
    key: draft.key,
    title: redact(draft.title.trim()).slice(0, TITLE_MAX),
    expected: redact(draft.expected).slice(0, FIELD_MAX),
    actual: redact(draft.actual).slice(0, FIELD_MAX),
    steps: redact(draft.steps).slice(0, FIELD_MAX),
    evidence: redact(JSON.stringify(evidence, null, 2)),
  }
}

export function loadReport(store: Pick<Storage, "getItem">, k: string): ReportDraft | null {
  try {
    const raw = store.getItem(k)
    if (!raw) return null
    const val: Partial<ReportDraft> = JSON.parse(raw)
    if (typeof val.key !== "string") return null
    return {
      key: val.key,
      title: str(val.title),
      expected: str(val.expected),
      actual: str(val.actual),
      steps: str(val.steps),
      server: str(val.server),
      board: str(val.board),
    }
  } catch {
    return null
  }
}

export function saveReport(store: Pick<Storage, "setItem" | "removeItem">, k: string, val: ReportDraft | null) {
  try {
    if (val) store.setItem(k, JSON.stringify(val))
    else store.removeItem(k)
  } catch {
    return
  }
}

function str(val: unknown): string {
  return typeof val === "string" ? val : ""
}
