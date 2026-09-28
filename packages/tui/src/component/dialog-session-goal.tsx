import { SessionGoal } from "@supercode/schema/session-goal"
import { createMemo, Show } from "solid-js"
import { useData } from "../context/data"
import { type DialogContext, useDialog } from "../ui/dialog"
import { DialogSelect, type DialogSelectOption } from "../ui/dialog-select"

/** The session goal and the `/goal` actions that apply to it. */
export function DialogSessionGoal(props: { sessionID: string; onCommand: (command: string) => void }) {
  const dialog = useDialog()
  const data = useData()
  const goal = createMemo(() => SessionGoal.fromMetadata(data.session.get(props.sessionID)?.metadata))
  const options = (info: SessionGoal.Info): DialogSelectOption<string>[] => [
    {
      category: "Goal",
      title: info.text,
      description: info.status,
      details: info.acceptance?.map((criterion) => {
        const found = info.evidence?.[criterion]
        return found ? `${found.status === "met" ? "✓" : "✗"} ${criterion} — ${found.evidence}` : `accept: ${criterion}`
      }),
      detailsWrap: true,
      value: "goal",
      onSelect: () => dialog.clear(),
    },
    ...[
      { command: "pause", title: "Pause", enabled: info.status === "active" },
      { command: "resume", title: "Resume", enabled: info.status !== "active" },
      { command: "done", title: "Mark complete", enabled: info.status !== "completed" },
      { command: "clear", title: "Clear", enabled: true },
    ]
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
  return (
    <Show when={goal()}>
      {(info) => <DialogSelect title="Session goal" options={options(info())} renderFilter={false} skipFilter />}
    </Show>
  )
}

DialogSessionGoal.show = (dialog: DialogContext, sessionID: string, onCommand: (command: string) => void) =>
  dialog.replace(() => <DialogSessionGoal sessionID={sessionID} onCommand={onCommand} />)
