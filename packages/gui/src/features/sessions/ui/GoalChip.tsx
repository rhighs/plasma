import type { SessionGoal } from "@supercode/schema/session-goal"

export function GoalChip({ goal, notice }: { goal: SessionGoal.Info | undefined; notice: string | undefined }) {
  const live = goal && goal.status !== "completed" ? goal : undefined
  if (!live && !notice) return null
  return (
    <div className="mr-2 flex min-w-0 max-w-[40ch] items-center gap-1.5 text-[11px] leading-4 text-content/55">
      {notice ? (
        <span role="status" className="truncate">
          {notice}
        </span>
      ) : live ? (
        <span title={live.text} className="truncate">
          {live.status === "active" ? "◎ " : ""}goal: {live.text}
          {live.status === "active" ? "" : ` (${live.status})`}
        </span>
      ) : null}
    </div>
  )
}
