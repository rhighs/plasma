export const CARD_VERSION = 1

export const CARD_LIMITS = {
  id: 128,
  title: 120,
  text: 2000,
  label: 80,
  items: 50,
  actions: 4,
  total: 32768,
} as const

export type CardState = "pending" | "completed" | "failed" | "stale"

export type CardAction = {
  id: string
  label: string
  intent: string
  confirm: boolean
  keep?: true
  value?: string
}

export type CardBody =
  | { kind: "plan"; items: { text: string; done: boolean }[] }
  | { kind: "progress"; label: string; percent: number }
  | { kind: "changes"; files: { path: string; added: number; removed: number }[] }
  | { kind: "tests"; passed: number; failed: number; skipped: number; failures: string[] }
  | { kind: "choice"; prompt: string; options: { id: string; label: string }[] }
  | { kind: "approval"; summary: string }

export type Card = {
  id: string
  rev: number
  title: string
  state: CardState
  fallback: string
  body: CardBody
  actions: CardAction[]
}

export type ParsedCard = { ok: true; card: Card } | { ok: false; reason: string; text: string }

const STATES: readonly string[] = ["pending", "completed", "failed", "stale"]

const INTENTS: Record<CardBody["kind"], readonly string[]> = {
  plan: ["approve_plan", "reject_plan"],
  progress: ["cancel"],
  changes: ["open_diff"],
  tests: ["rerun_tests", "open_failure"],
  choice: ["choose"],
  approval: ["approve", "reject"],
}

type Rec = Record<string, unknown>

const isRec = (val: unknown): val is Rec => typeof val === "object" && val !== null && !Array.isArray(val)

const clean = (val: string) => val.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f‪-‮⁦-⁩]/g, "")

const str = (val: unknown, max: number) => {
  if (typeof val !== "string") return undefined
  const out = clean(val)
  if (out.length === 0 || out.length > max) return undefined
  return out
}

const count = (val: unknown) =>
  typeof val === "number" && Number.isInteger(val) && val >= 0 && val <= 1e9 ? val : undefined

const list = (val: unknown) => (Array.isArray(val) && val.length <= CARD_LIMITS.items ? (val as unknown[]) : undefined)

export function parseCard(raw: unknown): ParsedCard {
  const text = isRec(raw) ? (str(raw.fallback, CARD_LIMITS.text) ?? str(raw.title, CARD_LIMITS.title) ?? "") : ""
  const fail = (reason: string): ParsedCard => ({ ok: false, reason, text })
  if (!isRec(raw)) return fail("malformed")
  if (raw.v !== CARD_VERSION) return fail("unsupported_version")
  if (JSON.stringify(raw).length > CARD_LIMITS.total) return fail("too_large")
  const id = str(raw.id, CARD_LIMITS.id)
  const title = str(raw.title, CARD_LIMITS.title)
  const fallback = str(raw.fallback, CARD_LIMITS.text)
  const rev = typeof raw.rev === "number" && Number.isSafeInteger(raw.rev) && raw.rev >= 0 ? raw.rev : undefined
  if (!id || !title || !fallback || rev === undefined) return fail("malformed")
  if (typeof raw.state !== "string" || !STATES.includes(raw.state)) return fail("malformed")
  const body = parseBody(raw.body)
  if (!body) return fail("unsupported_kind")
  const actions = parseActions(raw.actions, body)
  if (!actions) return fail("malformed")
  return { ok: true, card: { id, rev, title, state: raw.state as CardState, fallback, body, actions } }
}

function parseActions(raw: unknown, body: CardBody): CardAction[] | undefined {
  if (raw === undefined) return []
  if (!Array.isArray(raw) || raw.length > CARD_LIMITS.actions) return undefined
  const out = raw.map((item): CardAction | undefined => {
    if (!isRec(item)) return undefined
    const id = str(item.id, CARD_LIMITS.id)
    const label = str(item.label, CARD_LIMITS.label)
    const intent = str(item.intent, CARD_LIMITS.id)
    if (!id || !label || !intent || !INTENTS[body.kind].includes(intent)) return undefined
    if (item.confirm !== undefined && typeof item.confirm !== "boolean") return undefined
    if (item.keep !== undefined && typeof item.keep !== "boolean") return undefined
    const value = item.value === undefined ? undefined : str(item.value, CARD_LIMITS.id)
    if (item.value !== undefined && value === undefined) return undefined
    if (body.kind === "choice" && !body.options.some((o) => o.id === value)) return undefined
    return {
      id,
      label,
      intent,
      confirm: item.confirm === true,
      ...(item.keep === true ? { keep: true as const } : {}),
      ...(value === undefined ? {} : { value }),
    }
  })
  if (out.some((a) => a === undefined)) return undefined
  const acts = out as CardAction[]
  if (new Set(acts.map((a) => a.id)).size !== acts.length) return undefined
  return acts
}

function parseBody(raw: unknown): CardBody | undefined {
  if (!isRec(raw)) return undefined
  if (raw.kind === "plan") {
    const items = list(raw.items)?.map((it) => {
      if (!isRec(it)) return undefined
      const text = str(it.text, CARD_LIMITS.label * 4)
      return text === undefined ? undefined : { text, done: it.done === true }
    })
    if (!items || items.some((i) => i === undefined)) return undefined
    return { kind: "plan", items: items as { text: string; done: boolean }[] }
  }
  if (raw.kind === "progress") {
    const label = str(raw.label, CARD_LIMITS.label)
    const percent = count(raw.percent)
    if (!label || percent === undefined || percent > 100) return undefined
    return { kind: "progress", label, percent }
  }
  if (raw.kind === "changes") {
    const files = list(raw.files)?.map((it) => {
      if (!isRec(it)) return undefined
      const path = str(it.path, 512)
      const added = count(it.added)
      const removed = count(it.removed)
      if (!path || added === undefined || removed === undefined) return undefined
      return { path, added, removed }
    })
    if (!files || files.some((f) => f === undefined)) return undefined
    return { kind: "changes", files: files as { path: string; added: number; removed: number }[] }
  }
  if (raw.kind === "tests") {
    const passed = count(raw.passed)
    const failed = count(raw.failed)
    const skipped = count(raw.skipped)
    const failures = raw.failures === undefined ? [] : list(raw.failures)?.map((f) => str(f, CARD_LIMITS.label * 2))
    if (passed === undefined || failed === undefined || skipped === undefined) return undefined
    if (!failures || failures.some((f) => f === undefined)) return undefined
    return { kind: "tests", passed, failed, skipped, failures: failures as string[] }
  }
  if (raw.kind === "choice") {
    const prompt = str(raw.prompt, CARD_LIMITS.text)
    const options = list(raw.options)?.map((it) => {
      if (!isRec(it)) return undefined
      const id = str(it.id, CARD_LIMITS.id)
      const label = str(it.label, CARD_LIMITS.label)
      return id && label ? { id, label } : undefined
    })
    if (!prompt || !options || options.length === 0 || options.some((o) => o === undefined)) return undefined
    return { kind: "choice", prompt, options: options as { id: string; label: string }[] }
  }
  if (raw.kind === "approval") {
    const summary = str(raw.summary, CARD_LIMITS.text)
    return summary ? { kind: "approval", summary } : undefined
  }
  return undefined
}
