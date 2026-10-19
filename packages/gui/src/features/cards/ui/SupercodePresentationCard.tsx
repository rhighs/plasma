import { toRaw, type PresentationApi, type PresentationNav } from "../model/presentation"
import { usePresentation } from "../model/usePresentation"
import { GenerativeCard } from "./GenerativeCard"

export function SupercodePresentationCard({
  sessionID,
  api,
  onNavigate,
}: {
  sessionID: string
  api?: PresentationApi
  onNavigate(nav: PresentationNav): void
}) {
  const pres = usePresentation({ sessionID, api, onNavigate })
  if (!pres.desc || (pres.desc.card.status === "completed" && pres.desc.card.files.length === 0)) return null
  return (
    <section aria-label="Run status" className="mx-auto w-full max-w-4xl shrink-0 px-3 py-2">
      {pres.stale ? (
        <p role="status" className="mb-1 text-[11px] text-content/55">
          Server unreachable, showing last known state
        </p>
      ) : null}
      <GenerativeCard raw={toRaw(pres.desc)} onAction={pres.run} />
    </section>
  )
}
