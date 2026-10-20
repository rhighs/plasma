import type { HarnessCapabilitySnapshot, HarnessProvider, LocationRef, SupercodeClient } from "@supercode/client"
import { newSessionLocation } from "../../config/new-session-location"

/**
 * Creation is a server decision: this only exposes providers that the latest
 * capability read says can start a new run. The TUI never probes a local CLI.
 */
export function canCreateHarness(capabilities: readonly HarnessCapabilitySnapshot[], provider: HarnessProvider) {
  const capability = capabilities.find((item) => item.provider === provider)
  return capability?.readiness.state === "ready" && capability.actions.newRun
}

/**
 * Match native "new session" directory selection while keeping workspace
 * placement server-owned; the public harness contract accepts a directory only.
 */
export function harnessCreateLocation(input: {
  readonly mode: "launch" | "inherit"
  readonly launchDirectory: string
  readonly current?: LocationRef
  readonly unavailable?: LocationRef
}) {
  const location = newSessionLocation(input.mode, input.launchDirectory, input.current, input.unavailable)
  return { directory: location.directory }
}

export async function createHarnessSession(input: {
  readonly api: Pick<SupercodeClient["harness"], "create">
  readonly provider: HarnessProvider
  readonly location: { readonly directory: string }
  readonly sync: (sessionID: string) => Promise<unknown>
  readonly navigate: (sessionID: string) => void
}) {
  const detail = await input.api.create({ provider: input.provider, location: input.location })
  await input.sync(detail.snapshot.sessionID)
  input.navigate(detail.snapshot.sessionID)
  return detail.snapshot.sessionID
}
