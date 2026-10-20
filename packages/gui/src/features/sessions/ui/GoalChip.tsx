import type { SessionGoal } from "@supercode/schema/session-goal"

export function GoalChip({ goal }: { goal: SessionGoal.Info | undefined }) {
  if (!goal || goal.status === "completed") return null
  return (
    <div className="mr-2 flex min-w-0 max-w-[40ch] items-center gap-1.5 text-[11px] leading-4 text-content/55">
      <span title={goal.text} className="truncate">
        {goal.status === "active" ? "◎ " : ""}goal: {goal.text}
        {goal.status === "active" ? "" : ` (${goal.status})`}
      </span>
    </div>
  )
}
