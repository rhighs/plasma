import type { HarnessId } from "../../../features/sessions/model/session"
import { HARNESSES } from "../../../features/sessions/model/session"
import { resolveClaudeBinary, resolveCodexBinary } from "./child"
import { createSupercodeTransport } from "../providers/supercode/supercodeTransport"
import { isLiveHarness } from "./registry"
import {
  emitHarnessAvailability,
  harnessAvailabilityProbedAt,
  markHarnessAvailabilityProbed,
  setHarnessAvailability,
  type HarnessAvailability,
} from "./availabilityState"

export type { HarnessAvailability } from "./availabilityState"
export {
  getHarnessAvailabilitySnapshot,
  hasProbedHarnessAvailability,
  isHarnessAvailable,
  subscribeHarnessAvailability,
} from "./availabilityState"

/**
 * We only ever check whether the binary exists, never whether it is
 * authenticated, so the hint must not blame a login.
 */
const CLI: Record<HarnessId, { name: string; install?: string }> = {
  supercode: { name: "Supercode server" },
  claude: { name: "Claude Code CLI" },
  codex: { name: "Codex CLI" },
}

let inflight: Promise<void> | null = null

/** Each adapter's own binary resolver; the probe only checks that it exists. */
const RESOLVERS: Record<HarnessId, () => Promise<unknown>> = {
  supercode: async () => {
    if ((await createSupercodeTransport().connect()) !== "connected")
      throw new Error("No Supercode server is connected")
  },
  claude: resolveClaudeBinary,
  codex: resolveCodexBinary,
}

/**
 * A probe stats ~100 paths across the resolvers. The model picker and the
 * providers pane both probe on open, so without a TTL every open pays for it
 * again to learn what it already knows. Installing a CLI mid-session is rare,
 * and `force` covers it.
 */
const PROBE_TTL_MS = 30_000

export function harnessUnavailableHint(id: HarnessId): string {
  const { name, install } = CLI[id]
  if (id === "supercode") return "No Supercode server is connected. Check that it is running, then retry."
  const how = install ? ` (\`${install}\`)` : ""
  return `${name} not found${how}. Install it, or restart Supercode if it is already installed.`
}

export function probeHarnessAvailability(options?: { force?: boolean }): Promise<void> {
  if (inflight) return inflight
  const lastProbe = harnessAvailabilityProbedAt()
  if (!options?.force && lastProbe > 0 && Date.now() - lastProbe < PROBE_TTL_MS) {
    return Promise.resolve()
  }
  inflight = Promise.all(
    HARNESSES.map(async (id) => {
      if (!isLiveHarness(id)) return [id, false] as const
      try {
        await RESOLVERS[id]()
        return [id, true] as const
      } catch {
        return [id, false] as const
      }
    }),
  )
    .then((entries) => {
      const next = {} as HarnessAvailability
      for (const [id, ok] of entries) next[id] = ok
      setHarnessAvailability(next)
      emitHarnessAvailability()
    })
    .finally(() => {
      markHarnessAvailabilityProbed()
      inflight = null
    })
  return inflight
}
