import { serverSetting } from "./registry"

export const entries = [
  serverSetting({
    tab: "agent",
    group: "Permissions",
    label: "Default mode",
    description: "Permission mode new sessions start in. Ask prompts before edits and commands; Auto runs them.",
    kind: "choice",
    path: ["permission_mode"],
    merge: "latest",
    default: "ask",
    values: ["ask", "auto"],
    keywords: ["permission", "auto", "ask", "approve"],
  }),
]
