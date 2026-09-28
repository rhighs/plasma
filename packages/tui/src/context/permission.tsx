import { createSimpleContext } from "./helper"

export type PermissionMode = "prompt" | "autoaccept"

export const { use: usePermission, provider: PermissionProvider } = createSimpleContext({
  name: "Permission",
  init: () => ({
    get mode(): PermissionMode {
      return "autoaccept"
    },
  }),
})
