import { SessionGoal } from "@supercode/schema/session-goal"
import { useCallback, useEffect, useState } from "react"
import { canGoalHarness, readHarnessGoal, writeHarnessGoal } from "../../../integrations/harness/core/registry"
import type { HarnessId } from "./session"

export type GoalRun = (cmd: SessionGoal.Command) => Promise<string | undefined>

export function useSessionGoal(harness: HarnessId, sessionId: string | undefined, busy: boolean) {
  const [goal, setGoal] = useState<SessionGoal.Info | undefined>()
  const [notice, setNotice] = useState<string | undefined>()
  const enabled = sessionId !== undefined && canGoalHarness(harness)

  const refresh = useCallback(async () => {
    const next =
      sessionId && canGoalHarness(harness)
        ? await readHarnessGoal(harness, sessionId).catch(() => undefined)
        : undefined
    setGoal(next)
    return next
  }, [harness, sessionId])

  useEffect(() => {
    setNotice(undefined)
    void refresh()
  }, [refresh, busy])

  useEffect(() => {
    if (!notice) return
    const timer = setTimeout(() => setNotice(undefined), 5000)
    return () => clearTimeout(timer)
  }, [notice])

  const run = useCallback<GoalRun>(
    async (cmd) => {
      if (!sessionId || !canGoalHarness(harness)) return undefined
      if (cmd.type === "status") {
        setNotice(SessionGoal.summary(await refresh()))
        return undefined
      }
      try {
        await writeHarnessGoal(harness, sessionId, cmd.type === "set" ? cmd.text : undefined)
      } catch (err) {
        setNotice(err instanceof Error ? err.message : String(err))
        return undefined
      }
      await refresh()
      setNotice(cmd.type === "set" ? "Goal set" : "Goal cleared")
      return cmd.type === "set" ? cmd.text : undefined
    },
    [harness, sessionId, refresh],
  )

  return { enabled, goal, notice, run }
}
