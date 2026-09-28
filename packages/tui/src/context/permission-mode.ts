import type { ConfigEntry } from "@supercode/client"
import { createSignal } from "solid-js"

export type PermissionMode = "ask" | "auto"

export const modeKey = "permission_mode"

const [configured, setConfigured] = createSignal<PermissionMode>("ask")
const [next, setNext] = createSignal<PermissionMode | undefined>()

export function modeOf(metadata: { readonly [key: string]: unknown } | undefined): PermissionMode | undefined {
  const val = metadata?.[modeKey]
  return val === "ask" || val === "auto" ? val : undefined
}

export function configuredMode(entries: readonly ConfigEntry[]): PermissionMode {
  const doc = entries.findLast((entry) => entry.type === "document" && entry.info.permission_mode !== undefined)
  return (doc?.type === "document" ? doc.info.permission_mode : undefined) ?? "ask"
}

export const toggle = (mode: PermissionMode): PermissionMode => (mode === "auto" ? "ask" : "auto")

export const sessionMode = (metadata: { readonly [key: string]: unknown } | undefined) =>
  modeOf(metadata) ?? configured()

export const newSessionMode = () => next() ?? configured()

export { setConfigured as setConfiguredMode, setNext as setNewSessionMode }
