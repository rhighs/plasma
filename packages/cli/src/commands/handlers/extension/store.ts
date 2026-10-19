import { permissions } from "@supercode/plugin/extension"
import type { Permission } from "@supercode/plugin/extension"
import pkg from "../../../../package.json" with { type: "json" }

export const host = pkg.version

export const root = (data: string) => `${data}/extensions`

export const parsePermissions = (vals: readonly string[]) => {
  const bad = vals.filter((v) => !permissions.some((p) => p === v))
  if (bad.length) throw new Error(`unknown permission ${bad.join(", ")}`)
  return vals as readonly Permission[]
}
