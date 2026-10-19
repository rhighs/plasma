import { useCallback, useEffect, useRef, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import {
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  createSupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  agentErrorMessage,
  listSavedAgents,
  renameAgent,
  type AgentsTransport,
  type SavedAgent,
} from "../model/supercodeAgents"

export function AgentsPage({ cwd, transport }: { cwd: string; transport?: AgentsTransport }) {
  const [client] = useState(() => transport ?? createSupercodeTransport())
  const [agents, setAgents] = useState<SavedAgent[]>([])
  const [state, setState] = useState<"loading" | "ready" | "unavailable">("loading")
  const [editing, setEditing] = useState("")
  const [draft, setDraft] = useState("")
  const [failure, setFailure] = useState("")
  const gen = useRef(0)

  const refresh = useCallback(async () => {
    const req = ++gen.current
    setState("loading")
    setAgents([])
    try {
      const next = await listSavedAgents(client, cwd)
      if (gen.current !== req) return
      setAgents(next)
      setState("ready")
    } catch {
      if (gen.current === req) setState("unavailable")
    }
  }, [client, cwd])

  useEffect(() => {
    void refresh()
    const onConnection = () => void refresh()
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
    return () => {
      gen.current += 1
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
    }
  }, [refresh])

  const commit = async (id: string) => {
    setFailure("")
    try {
      await renameAgent(client, { directory: cwd, id, description: draft.trim() })
      setEditing("")
    } catch (err) {
      setFailure(agentErrorMessage(err))
    }
    await refresh()
  }

  if (state === "loading") return <p className="text-[13px] text-content/55">Loading agents…</p>
  if (state === "unavailable")
    return (
      <p className="text-[13px] text-content/55">
        Supercode server is unavailable. Saved agents need a running server.
      </p>
    )
  return (
    <div className="flex flex-col gap-3">
      {failure ? (
        <p role="alert" className="text-[12px] text-red-400">
          {failure}
        </p>
      ) : null}
      {agents.length === 0 ? (
        <p className="text-[13px] text-content/55">
          No saved agents yet. Use "Save as agent" on a Supercode session to keep the agent it ran as.
        </p>
      ) : null}
      <ul className="flex flex-col gap-2">
        {agents.map((agent) => (
          <li key={agent.id} className="flex flex-col gap-1.5 rounded-md border border-content/10 p-3 text-[12px]">
            <div className="flex items-center gap-2">
              <span className="font-medium text-content">{agent.name}</span>
              {agent.model ? <span className="text-content/50">{agent.model}</span> : null}
              {agent.steps ? <span className="text-content/50">{agent.steps} steps</span> : null}
              <span className="ml-auto text-content/45">
                from {agent.provenance.title || agent.provenance.sessionID.slice(-8)} ·{" "}
                {agent.provenance.date.slice(0, 10)}
                {agent.provenance.parent ? " · subagent" : ""}
              </span>
            </div>
            {editing === agent.id ? (
              <form
                className="flex items-center gap-2"
                onSubmit={(event) => {
                  event.preventDefault()
                  void commit(agent.id)
                }}
              >
                <input
                  autoFocus
                  aria-label={`Description for ${agent.name}`}
                  value={draft}
                  onChange={(event) => setDraft(event.target.value)}
                  className="h-8 min-w-0 flex-1 rounded-md border border-content/10 bg-content/5 px-2 text-[12px] text-content outline-none focus:border-content/30"
                />
                <SecondaryButton type="submit">Save</SecondaryButton>
                <SecondaryButton onClick={() => setEditing("")}>Cancel</SecondaryButton>
              </form>
            ) : (
              <div className="flex items-center gap-2">
                <span className="min-w-0 flex-1 truncate text-content/65">{agent.description || "No description"}</span>
                <SecondaryButton
                  aria-label={`Edit description of ${agent.name}`}
                  onClick={() => {
                    setEditing(agent.id)
                    setDraft(agent.description)
                  }}
                >
                  Edit
                </SecondaryButton>
              </div>
            )}
          </li>
        ))}
      </ul>
    </div>
  )
}
