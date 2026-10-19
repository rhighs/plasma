import type { BrowserPage, BrowserScreenshot, BrowserStatus } from "@supercode/client"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type Readiness = "ready" | "no-bridge" | "unpaired" | "no-extension" | "stale"

export const readiness = (status: BrowserStatus): Readiness => {
  if (!status.available) return "no-bridge"
  if (!status.connected) return status.paired ? "no-extension" : "unpaired"
  return status.stale ? "stale" : "ready"
}

const READINESS_TEXT: Record<Readiness, string> = {
  ready: "Connected to the browser extension",
  "no-bridge": "The browser bridge is not running",
  unpaired: "The browser extension is not paired",
  "no-extension": "The browser extension is not connected",
  stale: "The browser extension is out of date; reload it at chrome://extensions",
}

export const readinessText = (state: Readiness): string => READINESS_TEXT[state]

export type Ownership = "session" | "other" | "free"

export const ownership = (page: BrowserPage, sessionID: string): Ownership => {
  if (!page.owner) return "free"
  return page.owner === sessionID ? "session" : "other"
}

export type PaneSnapshot = {
  reachable: boolean
  status?: BrowserStatus
  pages: BrowserPage[]
  error?: string
}

const message = (err: unknown): string => (err instanceof Error && err.message ? err.message : "Browser request failed")

export const loadPane = async (
  transport: Pick<SupercodeTransport, "browserStatus" | "browserPages">,
  sessionID: string,
  withPages: boolean,
): Promise<PaneSnapshot> => {
  const status = await transport.browserStatus().then(
    (val) => ({ val }),
    () => undefined,
  )
  if (!status) return { reachable: false, pages: [] }
  if (!withPages || readiness(status.val) !== "ready") return { reachable: true, status: status.val, pages: [] }
  return transport.browserPages(sessionID).then(
    (pages): PaneSnapshot => ({ reachable: true, status: status.val, pages }),
    (err: unknown): PaneSnapshot => ({ reachable: true, status: status.val, pages: [], error: message(err) }),
  )
}

export type NavigateOutcome = { kind: "ok"; tabId: number; url: string } | { kind: "rejected"; message: string }

export const navigatePane = async (
  transport: Pick<SupercodeTransport, "browserNavigate">,
  sessionID: string,
  url: string,
  target?: BrowserPage,
): Promise<NavigateOutcome> => {
  const val = url.trim()
  if (!val) return { kind: "rejected", message: "Enter a URL" }
  if (target && ownership(target, sessionID) === "other")
    return { kind: "rejected", message: "That tab belongs to another session" }
  return transport.browserNavigate(sessionID, { url: val, ...(target ? { tabId: target.id } : {}) }).then(
    (res): NavigateOutcome => ({ kind: "ok", tabId: res.tabId, url: res.url }),
    (err: unknown): NavigateOutcome => ({ kind: "rejected", message: message(err) }),
  )
}

export type CaptureOutcome = { kind: "ok"; tabId: number; src: string } | { kind: "rejected"; message: string }

export const screenshotSrc = (shot: BrowserScreenshot): string => `data:${shot.mime};base64,${shot.data}`

export const capturePane = async (
  transport: Pick<SupercodeTransport, "browserScreenshot">,
  sessionID: string,
  target?: BrowserPage,
): Promise<CaptureOutcome> => {
  if (target && ownership(target, sessionID) === "other")
    return { kind: "rejected", message: "That tab belongs to another session" }
  return transport.browserScreenshot(sessionID, target ? { tabId: target.id } : {}).then(
    (shot): CaptureOutcome => ({ kind: "ok", tabId: shot.tabId, src: screenshotSrc(shot) }),
    (err: unknown): CaptureOutcome => ({ kind: "rejected", message: message(err) }),
  )
}
