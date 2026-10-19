import type { Session } from "./session"

/** Never expose the candidate as effective until session.switchModel is confirmed. */
export function pendingSupercodeSwitch(session: Session, model: string, settings: Record<string, string>): Session {
  return { ...session, pendingModelSwitch: { model, settings, status: "pending" } }
}

export function confirmedSupercodeSwitch(session: Session, model: string, settings: Record<string, string>): Session {
  return { ...session, model, modelSettings: settings, pendingModelSwitch: undefined }
}

export function rejectedSupercodeSwitch(
  session: Session,
  model: string,
  settings: Record<string, string>,
  error: unknown,
): Session {
  return {
    ...session,
    pendingModelSwitch: {
      model,
      settings,
      status: "error",
      error: error instanceof Error ? error.message : "Model switch failed",
    },
  }
}
