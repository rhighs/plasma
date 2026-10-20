import type { SessionGoal } from "@supercode/schema/session-goal"
import { useEffect, useState } from "react"
import { canGoalHarness, readHarnessGoal } from "../../../integrations/harness/core/registry"
import type { HarnessId } from "./session"

export function useSessionGoal(harness: HarnessId, sessionId: string | undefined, tick: unknown) {
  const [goal, setGoal] = useState<SessionGoal.Info | undefined>()

  useEffect(() => {
    if (!sessionId || !canGoalHarness(harness)) {
      setGoal(undefined)
      return
    }
    let live = true
    void readHarnessGoal(harness, sessionId)
      .catch(() => undefined)
      .then((next) => live && setGoal(next))
    return () => {
      live = false
    }
  }, [harness, sessionId, tick])

  return goal
}
