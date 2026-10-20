import type { ServerHarnessProvider } from "../../../../features/sessions/model/session"
import {
  createSupercodeTransport,
  type SupercodeHarnessCapability,
  type SupercodeTransport,
} from "./supercodeTransport"

type CapabilityMap = Partial<Record<ServerHarnessProvider, SupercodeHarnessCapability>>

const transport = createSupercodeTransport()
const listeners = new Set<() => void>()
const capabilities = new Map<string, CapabilityMap>()
let version = 0
const inflight = new Map<string, Promise<void>>()

export function subscribeServerHarnessCapabilities(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function getServerHarnessCapabilitiesSnapshot(): number {
  return version
}

export function serverHarnessCapability(
  provider: ServerHarnessProvider,
  directory?: string,
): SupercodeHarnessCapability | undefined {
  return capabilities.get(directory ?? "")?.[provider]
}

/** A harness is selectable only after the server says it is ready. */
export function isServerHarnessReady(provider: ServerHarnessProvider, directory?: string): boolean {
  return serverHarnessCapability(provider, directory)?.readiness.state === "ready"
}

export function serverHarnessReadinessHint(provider: ServerHarnessProvider, directory?: string): string {
  const readiness = serverHarnessCapability(provider, directory)?.readiness
  if (!readiness) return "Waiting for the Supercode server to report harness readiness"
  if (readiness.state === "ready") return "Ready"
  if (readiness.state === "authentication-required") {
    return readiness.detail ?? "Authentication is required on the Supercode server"
  }
  if (readiness.state === "configuration-required") {
    return readiness.detail ?? "Configuration is required on the Supercode server"
  }
  if (readiness.state === "unavailable")
    return readiness.reason ?? "The Supercode server reports this harness as unavailable"
  if (readiness.state === "missing") return "This harness is not available on the Supercode server"
  if (readiness.state === "unusable") return "This harness is not usable on the Supercode server"
  return "This harness is incompatible with the Supercode server"
}

/**
 * Refreshes the redacted capability snapshot from the server. The desktop
 * never probes provider binaries, credentials, or local configuration.
 */
export function refreshServerHarnessCapabilities(
  source: Pick<SupercodeTransport, "harnessCapabilities"> = transport,
  directory?: string,
): Promise<void> {
  const key = directory ?? ""
  const pending = inflight.get(key)
  if (pending) return pending
  const current = source
    .harnessCapabilities(directory)
    .then((entries) => {
      capabilities.set(
        key,
        entries.reduce<CapabilityMap>((result, entry) => {
          result[entry.provider] = entry
          return result
        }, {}),
      )
    })
    .catch(() => {
      capabilities.delete(key)
    })
    .finally(() => {
      version += 1
      inflight.delete(key)
      for (const listener of listeners) listener()
    })
  inflight.set(key, current)
  return current
}

/** Test seam for stateful picker tests. */
export function resetServerHarnessCapabilities(): void {
  capabilities.clear()
  version += 1
  inflight.clear()
  for (const listener of listeners) listener()
}
