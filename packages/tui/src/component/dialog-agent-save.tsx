import { DialogPrompt } from "../ui/dialog-prompt"
import { type DialogContext, useDialog } from "../ui/dialog"
import { useData } from "../context/data"
import { useToast } from "../ui/toast"
import { errorMessage } from "../util/error"

export type AgentSaveScope = "project" | "global"

export function DialogAgentSave(props: { sessionID: string; scope: AgentSaveScope; location?: { directory: string } }) {
  const dialog = useDialog()
  const data = useData()
  const toast = useToast()

  return (
    <DialogPrompt
      title={`Save agent (${props.scope})`}
      placeholder="Agent name"
      onConfirm={(value) => {
        const id = value.trim()
        if (!id) return
        void data.location.agent
          .save({ sessionID: props.sessionID, id, scope: props.scope }, props.location)
          .then((saved) => {
            dialog.clear()
            toast.show({ message: `Saved agent ${saved.id}`, variant: "success" })
          })
          .catch((error) =>
            toast.show({ message: `Failed to save agent: ${errorMessage(error)}`, variant: "error", duration: 5000 }),
          )
      }}
      onCancel={() => dialog.clear()}
    />
  )
}

DialogAgentSave.show = (
  dialog: DialogContext,
  sessionID: string,
  scope: AgentSaveScope,
  location?: { directory: string },
) => dialog.replace(() => <DialogAgentSave sessionID={sessionID} scope={scope} location={location} />)
