import { useState, type FormEvent } from "react"
import { Modal } from "../../../shared/ui/Modal"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  agentErrorMessage,
  agentIdError,
  saveAgentFromSession,
  type AgentScope,
  type AgentsTransport,
  type SavedAgent,
} from "../model/supercodeAgents"

export function SaveAgentDialog({
  directory,
  sessionID,
  sessionTitle,
  transport,
  onSaved,
  onClose,
}: {
  directory: string
  sessionID: string
  sessionTitle: string
  transport?: AgentsTransport
  onSaved: (agent: SavedAgent) => void
  onClose: () => void
}) {
  const [client] = useState(() => transport ?? createSupercodeTransport())
  const [id, setId] = useState("")
  const [description, setDescription] = useState("")
  const [scope, setScope] = useState<AgentScope>("project")
  const [error, setError] = useState("")
  const [busy, setBusy] = useState(false)

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    const name = id.trim()
    const bad = agentIdError(name)
    if (bad) {
      setError(bad)
      return
    }
    setBusy(true)
    try {
      onSaved(
        await saveAgentFromSession(client, {
          directory,
          sessionID,
          id: name,
          scope,
          ...(description.trim() ? { description: description.trim() } : {}),
        }),
      )
    } catch (err) {
      setError(agentErrorMessage(err))
      setBusy(false)
    }
  }

  return (
    <Modal title="Save as agent" description={sessionTitle} size="sm" onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-4 p-4 text-[12px]">
        <label className="flex flex-col gap-1.5">
          <span className="font-medium text-content/80">Name</span>
          <input
            autoFocus
            value={id}
            aria-label="Agent name"
            aria-invalid={error ? true : undefined}
            placeholder="reviewer"
            onChange={(event) => {
              setId(event.target.value)
              if (error) setError("")
            }}
            className="h-9 rounded-md border border-content/10 bg-content/5 px-2.5 text-[13px] text-content outline-none placeholder:text-content/30 focus:border-content/30"
          />
        </label>
        <label className="flex flex-col gap-1.5">
          <span className="font-medium text-content/80">Description</span>
          <input
            value={description}
            aria-label="Agent description"
            placeholder="What this agent is for"
            onChange={(event) => setDescription(event.target.value)}
            className="h-9 rounded-md border border-content/10 bg-content/5 px-2.5 text-[13px] text-content outline-none placeholder:text-content/30 focus:border-content/30"
          />
        </label>
        <label className="flex flex-col gap-1.5">
          <span className="font-medium text-content/80">Scope</span>
          <select
            aria-label="Agent scope"
            value={scope}
            onChange={(event) => setScope(event.target.value === "global" ? "global" : "project")}
            className="h-9 rounded-md border border-content/10 bg-transparent px-2 text-[13px] text-content"
          >
            <option value="project">Project (stored in this repository)</option>
            <option value="global">Global (stored on this machine)</option>
          </select>
        </label>
        <p className="text-[11px] text-content/45">
          Saves the model, instructions, permissions and limits this session runs with. Credentials are never saved.
        </p>
        {error ? (
          <p role="alert" className="text-[11px] text-red-400">
            {error}
          </p>
        ) : null}
        <div className="flex items-center justify-end gap-2">
          <button
            type="button"
            onClick={onClose}
            className="rounded-md px-3 py-1.5 hover:bg-content/8 active:scale-[0.97]"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={busy}
            className="rounded-md bg-accent px-3 py-1.5 font-medium text-white hover:brightness-110 active:scale-[0.97] disabled:opacity-50"
          >
            Save agent
          </button>
        </div>
      </form>
    </Modal>
  )
}
