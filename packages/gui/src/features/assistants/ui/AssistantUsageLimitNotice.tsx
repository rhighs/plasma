import { HARNESS_TITLE, type Session } from "../../sessions/model/session"
import { UsageLimitNotice } from "../../sessions/ui/UsageLimitNotice"

/** Usage limits are presentation-only; the server owns model and account choices. */
export function AssistantUsageLimitNotice({
  session,
  onResume,
  onResumeAtReset,
}: {
  session: Session
  onResume: () => void
  onResumeAtReset: (enabled: boolean) => void
}) {
  if (!session.usageLimit) return null
  return (
    <UsageLimitNotice
      variant="assistant"
      limit={session.usageLimit}
      providerName={HARNESS_TITLE[session.harness]}
      onResume={onResume}
      onResumeAtReset={onResumeAtReset}
    />
  )
}
