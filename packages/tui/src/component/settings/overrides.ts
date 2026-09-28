import type { ConfigEntry, JsonValue } from "@supercode/client"
import { isDeepEqual } from "remeda"
import { display, get, type Setting } from "./registry"

export function override(
  setting: Pick<Setting, "path" | "merge">,
  global: { readonly [key: string]: JsonValue },
  entries: readonly ConfigEntry[],
): { value: unknown } | undefined {
  if (!setting.merge || setting.merge === "additive") return
  const probe = setting.merge === "latest" ? setting.path.slice(0, 1) : setting.path
  const doc = entries.findLast((entry) => entry.type === "document" && get(entry.info, probe) !== undefined)
  if (doc?.type !== "document") return
  const value = get(doc.info, setting.path)
  if (isDeepEqual(value, get(global, setting.path))) return
  return { value }
}

export function badge(setting: Setting, value: unknown) {
  return `overridden by project → ${display(setting, value)}`
}
