import type {
  HarnessActions,
  HarnessBinding,
  HarnessCapabilitySnapshot,
  HarnessExecutionKind,
  HarnessFreshness,
  HarnessLifecycle,
  HarnessReadiness,
  HarnessSnapshot,
} from "@supercode/client"
import type { ResolvedTheme } from "@supercode/theme/tui"
import { createMemo, For, Show } from "solid-js"
import { useTheme } from "../../context/theme"

export type HarnessControl = keyof HarnessActions

export type HarnessPresentation = {
  provider: string
  lifecycle: string
  detail?: string
  tone: "active" | "neutral" | "warning" | "error"
  controls: Record<HarnessControl, boolean>
}

/**
 * Turns the server's provider-neutral state into the compact vocabulary used
 * by both the session header and the sidebar. Mutations are intentionally
 * unavailable until snapshot reconciliation is fresh: live activity is only
 * an optimization and must never authorize a stale control.
 */
export function harnessPresentation(
  snapshot: Pick<HarnessSnapshot, "provider" | "lifecycle" | "freshness" | "recoveryReason">,
  capability: HarnessCapabilitySnapshot,
): HarnessPresentation {
  const lifecycle = lifecycleLabel(snapshot.lifecycle)
  const active = isActiveLifecycle(snapshot.lifecycle)
  const readiness = active ? {} : readinessLabel(capability.readiness)
  const freshness = freshnessLabel(snapshot.freshness)
  const detail = readiness.detail ?? (snapshot.lifecycle === "recovery-required" ? snapshot.recoveryReason : undefined)
  const fresh =
    snapshot.freshness === "fresh" &&
    capability.freshness !== "initial-sync" &&
    capability.freshness !== "stale-reconciling" &&
    capability.freshness !== "replay-failed" &&
    (active || capability.readiness.state === "ready")
  const controls = Object.fromEntries(
    Object.entries(capability.actions).map(([action, enabled]) => [action, fresh && enabled]),
  ) as Record<HarnessControl, boolean>

  return {
    provider: providerLabel(snapshot.provider),
    lifecycle: active ? (freshness ?? lifecycle) : (readiness.label ?? freshness ?? lifecycle),
    detail,
    tone: presentationTone(snapshot.lifecycle, capability.readiness.state, snapshot.freshness, active),
    controls,
  }
}

/** A short, server-derived identity tag for session lists before their detail has been synchronized. */
export function harnessSessionLabel(input: {
  executionKind?: HarnessExecutionKind
  harness?: HarnessBinding
}): string | undefined {
  if (input.executionKind !== "harness") return undefined
  return input.harness ? providerLabel(input.harness.provider).toLowerCase() : "harness"
}

export function HarnessStatus(props: {
  snapshot: HarnessSnapshot
  capability: HarnessCapabilitySnapshot
  onControl?: Partial<Record<HarnessControl, () => void | Promise<unknown>>>
}) {
  const theme = useTheme()
  const presentation = createMemo(() => harnessPresentation(props.snapshot, props.capability))
  const visibleControls = createMemo(() =>
    (Object.keys(presentation().controls) as HarnessControl[]).filter(
      (control) => presentation().controls[control] && props.onControl?.[control] !== undefined,
    ),
  )

  return (
    <box flexShrink={0} flexDirection="column" marginBottom={1}>
      <box height={1} flexDirection="row" gap={1}>
        <text wrapMode="none" flexShrink={0} fg={theme.text.muted}>
          {presentation().provider}
        </text>
        <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={tone(theme, presentation().tone)}>
          {presentation().lifecycle}
        </text>
      </box>
      <Show when={presentation().detail}>
        {(detail) => (
          <text wrapMode="word" fg={theme.text.muted}>
            {detail()}
          </text>
        )}
      </Show>
      <Show when={visibleControls().length > 0 && props.onControl}>
        <box height={1} flexDirection="row" gap={1}>
          <For each={visibleControls()}>
            {(control) => (
              <text
                wrapMode="none"
                fg={theme.text.action.secondary.base}
                onMouseUp={() => void props.onControl?.[control]?.()}
              >
                {controlLabel(control)}
              </text>
            )}
          </For>
        </box>
      </Show>
    </box>
  )
}

function providerLabel(provider: HarnessSnapshot["provider"]) {
  if (provider === "codex") return "Codex"
  return "Claude Code"
}

function lifecycleLabel(lifecycle: HarnessLifecycle) {
  if (lifecycle === "launching") return "Starting"
  if (lifecycle === "running") return "Running"
  if (lifecycle === "waiting") return "Waiting for input"
  if (lifecycle === "stopping") return "Stopping"
  if (lifecycle === "settled") return "Settled"
  if (lifecycle === "recovery-required") return "Recovery required"
  return "Ready"
}

function isActiveLifecycle(lifecycle: HarnessLifecycle) {
  return lifecycle === "launching" || lifecycle === "running" || lifecycle === "waiting" || lifecycle === "stopping"
}

function readinessLabel(readiness: HarnessReadiness): { label?: string; detail?: string } {
  if (readiness.state === "unavailable") return { label: "Unavailable", detail: readiness.reason }
  if (readiness.state === "missing") return { label: "Provider not installed" }
  if (readiness.state === "unusable") return { label: "Could not start provider" }
  if (readiness.state === "incompatible") return { label: "Unsupported provider protocol" }
  if (readiness.state === "authentication-required")
    return { label: "Authentication required", detail: readiness.detail }
  if (readiness.state === "configuration-required") return { label: "Configuration required", detail: readiness.detail }
  return {}
}

function freshnessLabel(freshness: HarnessFreshness) {
  if (freshness === "initial-sync") return "Syncing server state"
  if (freshness === "stale-reconciling") return "Refreshing server state"
  if (freshness === "replay-failed") return "Could not synchronize server state"
  return undefined
}

function presentationTone(
  lifecycle: HarnessLifecycle,
  readiness: HarnessReadiness["state"],
  freshness: HarnessFreshness,
  active: boolean,
): HarnessPresentation["tone"] {
  if (
    freshness === "replay-failed" ||
    lifecycle === "recovery-required" ||
    (!active &&
      (readiness === "unavailable" ||
        readiness === "missing" ||
        readiness === "unusable" ||
        readiness === "incompatible"))
  )
    return "error"
  if (
    (!active && (readiness === "authentication-required" || readiness === "configuration-required")) ||
    lifecycle === "waiting"
  )
    return "warning"
  if (lifecycle === "launching" || lifecycle === "running" || lifecycle === "stopping") return "active"
  return "neutral"
}

function controlLabel(control: HarnessControl) {
  if (control === "newRun") return "new run"
  return control
}

function tone(theme: ResolvedTheme, value: HarnessPresentation["tone"]) {
  if (value === "active") return theme.text.activity
  if (value === "warning") return theme.text.feedback.warning.base
  if (value === "error") return theme.text.feedback.error.base
  return theme.text.muted
}
