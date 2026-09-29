import { SessionGoal } from "@supercode/schema/session-goal"
import { createMemo, Show } from "solid-js"
import { useData } from "../context/data"
import { useNow } from "../component/progress/pulse"
import { type DialogContext, useDialog } from "../ui/dialog"
import { DialogSelect, type DialogSelectOption } from "../ui/dialog-select"
import { goalHeadline, goalRun } from "../util/goal"

/** The session goal, what it has found so far, and the `/goal` actions that apply to it. */
export function DialogSessionGoal(props: { sessionID: string; onCommand: (command: string) => void; onEdit?: () => void }) {
  const dialog = useDialog()
  const data = useData()
  const goal = createMemo(() => SessionGoal.fromMetadata(data.session.get(props.sessionID)?.metadata))
  const now = useNow(() => goal()?.status === "active")
  const options = (info: SessionGoal.Info): DialogSelectOption<string>[] => {
    const run = goalRun(data.session.message.list(props.sessionID))
    const found = SessionGoal.met(info)
    return [
      {
        category: "Goal",
        title: info.text,
        description: goalHeadline(info, run, { now: now(), cost: data.session.cost(props.sessionID) }),
        details: (info.acceptance ?? []).map((criterion) => {
          const evidence = info.evidence?.[criterion]
          if (evidence) return `${evidence.status === "met" ? "✓" : "✗"} ${criterion} — ${evidence.evidence}`
          return `accept: ${criterion}`
        }),
        detailsWrap: true,
        value: "goal",
        onSelect: () => dialog.clear(),
      },
      ...(found && info.status !== "completed"
        ? [
            {
              category: "Goal",
              title: "Every criterion has met evidence",
              description: "Mark complete to close the goal, or keep working with resume",
              value: "goal-met",
              onSelect: () => dialog.clear(),
            },
          ]
        : []),
      ...[
        { command: "pause", title: "Pause", enabled: info.status === "active" },
        { command: "resume", title: "Resume", enabled: info.status !== "active" },
        { command: "done", title: "Mark complete", enabled: info.status !== "completed" },
        ...(props.onEdit ? [{ command: "edit", title: "Change the condition", enabled: true }] : []),
        { command: "clear", title: "Clear", enabled: true },
      ]
        .filter((action) => action.enabled)
        .map((action) => ({
          category: "Actions",
          title: action.title,
          value: action.command,
          onSelect: () => {
            dialog.clear()
            if (action.command === "edit") return props.onEdit?.()
            props.onCommand(action.command)
          },
        })),
    ]
  }
  return (
    <Show when={goal()}>
      {(info) => <DialogSelect title="Session goal" options={options(info())} renderFilter={false} skipFilter />}
    </Show>
  )
}

DialogSessionGoal.show = (
  dialog: DialogContext,
  sessionID: string,
  onCommand: (command: string) => void,
  onEdit?: () => void,
) => dialog.replace(() => <DialogSessionGoal sessionID={sessionID} onCommand={onCommand} onEdit={onEdit} />)
