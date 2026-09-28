import type { SessionGoal } from "@supercode/schema/session-goal"
import { type DialogContext, useDialog } from "../ui/dialog"
import { DialogSelect, type DialogSelectOption } from "../ui/dialog-select"

/** The session goal and the `/goal` actions that apply to it. */
export function DialogSessionGoal(props: { goal: SessionGoal.Info; onCommand: (command: string) => void }) {
  const dialog = useDialog()
  const actions = [
    { command: "pause", title: "Pause", enabled: props.goal.status === "active" },
    { command: "resume", title: "Resume", enabled: props.goal.status !== "active" },
    { command: "done", title: "Mark complete", enabled: props.goal.status !== "completed" },
    { command: "clear", title: "Clear", enabled: true },
  ]
  const options: DialogSelectOption<string>[] = [
    {
      category: "Goal",
      title: props.goal.text,
      description: props.goal.status,
      details: props.goal.acceptance?.map((criterion) => {
        const found = props.goal.evidence?.[criterion]
        return found ? `${found.status === "met" ? "✓" : "✗"} ${criterion} — ${found.evidence}` : `accept: ${criterion}`
      }),
      detailsWrap: true,
      value: "goal",
      onSelect: () => dialog.clear(),
    },
    ...actions
      .filter((action) => action.enabled)
      .map((action) => ({
        category: "Actions",
        title: action.title,
        value: action.command,
        onSelect: () => {
          dialog.clear()
          props.onCommand(action.command)
        },
      })),
  ]
  return <DialogSelect title="Session goal" options={options} renderFilter={false} skipFilter />
}

DialogSessionGoal.show = (dialog: DialogContext, goal: SessionGoal.Info, onCommand: (command: string) => void) =>
  dialog.replace(() => <DialogSessionGoal goal={goal} onCommand={onCommand} />)
