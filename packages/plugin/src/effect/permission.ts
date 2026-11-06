import type { PermissionApi } from "@plasma/client/effect/api"
import type { Agent } from "@plasma/schema/agent"
import type { Permission } from "@plasma/schema/permission"
import type { Session } from "@plasma/schema/session"
import type { Hooks } from "./registration.js"

export interface PermissionEvaluation {
  readonly sessionID: Session.ID
  readonly agent?: Agent.ID
  readonly action: string
  readonly resources: ReadonlyArray<string>
  readonly metadata?: Record<string, unknown>
  readonly source?: Permission.Source
  effect: Permission.Effect
  message?: string
}

export interface PermissionHooks {
  readonly evaluate: PermissionEvaluation
}

export type PermissionDomain = Pick<PermissionApi<unknown>, "list" | "get" | "reply"> & {
  readonly hook: Hooks<PermissionHooks>
  /** Pure rule lookup: the last rule matching both action and resource wins. */
  readonly evaluate: (action: string, resource: string, ruleset: Permission.Ruleset) => Permission.Rule
}
