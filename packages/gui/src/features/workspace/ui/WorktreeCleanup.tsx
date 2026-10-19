import { useCallback, useEffect, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  cleanupWorktree,
  confirmPhrase,
  inspectWorktrees,
  type WorktreeRow,
  type WorktreeTransport,
} from "../model/worktreeCleanup"

const label = {
  dirty: "uncommitted changes",
  unknown: "state could not be read",
  sessions: "open sessions",
} as const

export function WorktreeCleanup({ directory, transport }: { directory?: string; transport?: WorktreeTransport }) {
  const [t] = useState(() => transport ?? createSupercodeTransport())
  const [projectID, setProjectID] = useState<string>()
  const [rows, setRows] = useState<WorktreeRow[]>([])
  const [pending, setPending] = useState<WorktreeRow>()
  const [error, setError] = useState("")
  const [typed, setTyped] = useState("")

  const load = useCallback(async () => {
    if (!directory) return
    setError("")
    try {
      const res = await inspectWorktrees(t, directory)
      setProjectID(res.projectID)
      setRows(res.rows)
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load worktrees")
    }
  }, [t, directory])

  useEffect(() => {
    setPending(undefined)
    void load()
  }, [load])

  const remove = async (row: WorktreeRow, confirmed: boolean) => {
    if (!confirmed) setTyped("")
    if (!projectID) return
    setError("")
    try {
      const res = await cleanupWorktree(t, projectID, row.directory, confirmed ? row.reasons : [], typed)
      setPending(res.kind === "confirm" ? res.row : undefined)
      if (res.kind === "removed") await load()
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not remove worktree")
      setPending(undefined)
    }
  }

  return (
    <section aria-label="Worktrees" className="space-y-3 rounded-xl border border-content/10 p-4 text-[12px]">
      <div className="flex items-center justify-between">
        <h3 className="font-medium text-content">Worktrees</h3>
        <SecondaryButton onClick={() => void load()}>Refresh</SecondaryButton>
      </div>
      {error ? (
        <p role="alert" className="text-red-400">
          {error}
        </p>
      ) : null}
      {rows.length === 0 ? <p className="text-content/55">No removable worktrees for this project.</p> : null}
      <ul className="space-y-2">
        {rows.map((row) => (
          <li key={row.directory} className="space-y-1">
            <div className="flex items-center justify-between gap-3">
              <span className="truncate text-content" title={row.directory}>
                {row.directory}
              </span>
              <SecondaryButton onClick={() => void remove(row, false)}>Remove</SecondaryButton>
            </div>
            <p className="text-content/55">
              {row.reasons.length === 0 ? "Clean, no open sessions" : row.reasons.map((r) => label[r]).join(", ")}
            </p>
            {pending?.directory === row.directory ? (
              <div role="alertdialog" aria-label="Confirm worktree removal" className="space-y-2">
                <p className="text-red-400">
                  Removing this worktree discards: {pending.reasons.map((r) => label[r]).join(", ")}.
                  {pending.changes?.length ? ` Files: ${pending.changes.join(", ")}.` : ""}
                </p>
                <label className="block space-y-1">
                  <span>
                    Type <strong>{confirmPhrase(pending.directory)}</strong> to confirm
                  </span>
                  <input
                    aria-label="Confirmation"
                    className="w-full rounded border border-content/10 bg-transparent px-2 py-1"
                    value={typed}
                    onChange={(e) => setTyped(e.target.value)}
                  />
                </label>
                <div className="flex gap-3">
                  <SecondaryButton
                    disabled={typed !== confirmPhrase(pending.directory)}
                    onClick={() => void remove(pending, true)}
                  >
                    Remove anyway
                  </SecondaryButton>
                  <SecondaryButton
                    onClick={() => {
                      setPending(undefined)
                      setTyped("")
                    }}
                  >
                    Cancel
                  </SecondaryButton>
                </div>
              </div>
            ) : null}
          </li>
        ))}
      </ul>
    </section>
  )
}
