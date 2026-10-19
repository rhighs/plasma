import { useState } from "react"
import { parseCard, type Card, type CardAction, type CardState } from "../model/card"

export type CardActionResult = "completed" | "failed" | "stale" | "idle"

export type CardActionReq = { cardID: string; rev: number; actionID: string; intent: string; value?: string }

type Props = {
  raw: unknown
  onAction?: (req: CardActionReq) => Promise<CardActionResult>
}

const STATE_LABEL: Record<CardState, string> = {
  pending: "Pending",
  completed: "Completed",
  failed: "Failed",
  stale: "Out of date",
}

const BTN =
  "min-h-[44px] rounded-lg border border-content/15 px-3 text-[13px] hover:bg-content/5 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent disabled:opacity-50"

export function GenerativeCard({ raw, onAction }: Props) {
  const parsed = parseCard(raw)
  if (!parsed.ok)
    return (
      <p data-card-fallback={parsed.reason} className="whitespace-pre-wrap text-[13px] text-content/70">
        {parsed.text}
      </p>
    )
  return <CardView key={`${parsed.card.id}:${parsed.card.rev}`} card={parsed.card} onAction={onAction} />
}

function CardView({ card, onAction }: { card: Card; onAction: Props["onAction"] }) {
  const [busy, setBusy] = useState<string | null>(null)
  const [confirming, setConfirming] = useState<string | null>(null)
  const [result, setResult] = useState<Exclude<CardActionResult, "idle"> | null>(null)
  const state: CardState = busy ? "pending" : (result ?? card.state)
  const shown = card.actions.filter(
    (act) => state !== "stale" && (act.keep || state === "pending" || state === "failed"),
  )
  const locked = busy !== null || !onAction

  const run = async (act: CardAction) => {
    if (busy || !onAction) return
    setConfirming(null)
    setBusy(act.id)
    const res = await onAction({
      cardID: card.id,
      rev: card.rev,
      actionID: act.id,
      intent: act.intent,
      value: act.value,
    }).catch((): CardActionResult => "failed")
    setBusy(null)
    setResult(res === "idle" ? null : res)
  }

  return (
    <section
      role="group"
      aria-label={card.title}
      aria-busy={busy !== null}
      data-card={card.id}
      data-card-state={state}
      className="flex w-full max-w-[min(32rem,100%)] min-w-0 flex-col gap-2 rounded-xl border border-content/10 p-3 font-sans text-[13px] text-content"
    >
      <header className="flex items-center justify-between gap-2">
        <h3 className="min-w-0 truncate text-[13px] font-medium">{card.title}</h3>
        <span className="shrink-0 text-[11px] text-content/55">{STATE_LABEL[state]}</span>
      </header>
      <Body card={card} />
      <p role="status" aria-live="polite" className="sr-only">
        {STATE_LABEL[state]}
      </p>
      {shown.length > 0 ? (
        <div className="flex flex-wrap gap-2">
          {shown.map((act) =>
            confirming === act.id ? (
              <span key={act.id} className="flex items-center gap-2">
                <button type="button" disabled={locked} onClick={() => void run(act)} className={BTN}>
                  {`Confirm ${act.label}`}
                </button>
                <button type="button" onClick={() => setConfirming(null)} className={BTN}>
                  Cancel
                </button>
              </span>
            ) : (
              <button
                key={act.id}
                type="button"
                disabled={locked}
                onClick={() => (act.confirm ? setConfirming(act.id) : void run(act))}
                className={BTN}
              >
                {act.label}
              </button>
            ),
          )}
        </div>
      ) : null}
    </section>
  )
}

function Body({ card }: { card: Card }) {
  const body = card.body
  if (body.kind === "plan")
    return (
      <ol className="flex flex-col gap-1">
        {body.items.map((it, idx) => (
          <li key={idx} data-done={it.done} className={it.done ? "text-content/55 line-through" : ""}>
            {it.text}
          </li>
        ))}
      </ol>
    )
  if (body.kind === "progress")
    return (
      <div>
        <div className="mb-1">{body.label}</div>
        <div
          role="progressbar"
          aria-label={body.label}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={body.percent}
          className="h-1.5 w-full rounded bg-content/10"
        >
          <div className="h-full rounded bg-accent" style={{ width: `${body.percent}%` }} />
        </div>
      </div>
    )
  if (body.kind === "changes")
    return (
      <ul className="flex flex-col gap-1">
        {body.files.map((f, idx) => (
          <li key={idx} className="flex justify-between gap-2">
            <span className="min-w-0 truncate">{f.path}</span>
            <span className="shrink-0">{`+${f.added} -${f.removed}`}</span>
          </li>
        ))}
      </ul>
    )
  if (body.kind === "tests")
    return (
      <div>
        <div>{`${body.passed} passed, ${body.failed} failed, ${body.skipped} skipped`}</div>
        <ul>
          {body.failures.map((f, idx) => (
            <li key={idx}>{f}</li>
          ))}
        </ul>
      </div>
    )
  if (body.kind === "choice") return <p>{body.prompt}</p>
  return <p className="whitespace-pre-wrap">{body.summary}</p>
}
