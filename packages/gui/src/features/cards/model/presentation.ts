import type { PresentationDescriptor, PresentationOutcome } from "@supercode/client"
import type { CardActionReq, CardActionResult } from "../ui/GenerativeCard"

export type PresentationApi = {
  presentation(sessionID: string): Promise<PresentationDescriptor>
  presentationAct(input: {
    sessionID: string
    descriptorID: string
    version: number
    revision: number
    actionID: string
    clientKey: string
  }): Promise<PresentationOutcome>
}

export type PresentationNav = { type: "diff"; sessionID: string }

export const toRaw = (desc: PresentationDescriptor) => ({
  v: desc.version,
  id: desc.id,
  rev: desc.revision,
  title: desc.card.title,
  state: desc.card.status,
  fallback: desc.card.fallback,
  body: { kind: "changes", files: desc.card.files },
  actions: desc.actions.map((act) => ({ id: act.id, label: act.label, intent: act.id, confirm: false, keep: true })),
})

export const newer = (prev: PresentationDescriptor | undefined, next: PresentationDescriptor) =>
  prev && prev.id === next.id && next.revision < prev.revision ? prev : next

export function createActionRunner(opts: {
  api: Pick<PresentationApi, "presentationAct">
  sessionID: string
  current(): PresentationDescriptor | undefined
  onNavigate(nav: PresentationNav): void
  onStale(): void
}) {
  const keys = new Map<string, string>()
  return async (req: CardActionReq): Promise<CardActionResult> => {
    const desc = opts.current()
    if (!desc || desc.id !== req.cardID) return "stale"
    const slot = `${req.cardID}:${req.rev}:${req.actionID}`
    const clientKey = keys.get(slot) ?? crypto.randomUUID()
    keys.set(slot, clientKey)
    const out = await opts.api.presentationAct({
      sessionID: opts.sessionID,
      descriptorID: req.cardID,
      version: desc.version,
      revision: req.rev,
      actionID: req.actionID,
      clientKey,
    })
    keys.delete(slot)
    if (out.status === "rejected") {
      if (out.reason !== "stale") return "failed"
      opts.onStale()
      return "stale"
    }
    if (out.navigation) opts.onNavigate(out.navigation)
    return "idle"
  }
}
