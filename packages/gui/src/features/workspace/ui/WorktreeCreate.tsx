import { useCallback, useEffect, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { createWorktree, loadCreateContext, type CreateContext, type CreateTransport } from "../model/worktreeCreate"

export function WorktreeCreate({ directory, transport }: { directory?: string; transport?: CreateTransport }) {
  const [t] = useState(() => transport ?? createSupercodeTransport())
  const [ctx, setCtx] = useState<CreateContext>()
  const [branch, setBranch] = useState("")
  const [location, setLocation] = useState("")
  const [name, setName] = useState("")
  const [runSetup, setRunSetup] = useState(false)
  const [setup, setSetup] = useState("")
  const [notice, setNotice] = useState("")
  const [error, setError] = useState("")

  const load = useCallback(async () => {
    if (!directory) return
    try {
      const res = await loadCreateContext(t, directory)
      setCtx(res)
      setSetup(res?.setup ?? "")
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load project")
    }
  }, [t, directory])

  useEffect(() => {
    void load()
  }, [load])

  if (!ctx) return null

  const attempt = async (fn: () => Promise<void>) => {
    setError("")
    setNotice("")
    try {
      await fn()
    } catch (err) {
      setError(err instanceof Error ? err.message : "Request failed")
    }
  }

  const saveSetup = () =>
    attempt(async () => {
      await t.setSetupCommand(ctx.projectID, setup.trim())
      setCtx({ ...ctx, setup: setup.trim() })
      setRunSetup(false)
      setNotice("Setup command saved. It runs only when you approve it for a new worktree.")
    })

  const create = () =>
    attempt(async () => {
      const res = await createWorktree(t, ctx, { branch, location, name, runSetup })
      setNotice(`Created ${res.directory}${res.setupRan ? " and ran the setup command" : ""}`)
    })

  return (
    <section aria-label="New worktree" className="space-y-3 rounded-xl border border-content/10 p-4 text-[12px]">
      <h3 className="font-medium text-content">New worktree</h3>
      {error ? (
        <p role="alert" className="text-red-400">
          {error}
        </p>
      ) : null}
      {notice ? <p role="status">{notice}</p> : null}
      <label className="block space-y-1">
        <span>Base branch</span>
        <select
          aria-label="Base branch"
          className="w-full rounded border border-content/10 bg-transparent px-2 py-1"
          value={branch}
          onChange={(e) => setBranch(e.target.value)}
        >
          <option value="">Current HEAD</option>
          {ctx.branches.map((b) => (
            <option key={b} value={b}>
              {b}
            </option>
          ))}
        </select>
      </label>
      <label className="block space-y-1">
        <span>Location</span>
        <input
          aria-label="Location"
          className="w-full rounded border border-content/10 bg-transparent px-2 py-1"
          value={location}
          placeholder="Server default"
          onChange={(e) => setLocation(e.target.value)}
        />
      </label>
      <label className="block space-y-1">
        <span>Name</span>
        <input
          aria-label="Name"
          className="w-full rounded border border-content/10 bg-transparent px-2 py-1"
          value={name}
          placeholder="Generated"
          onChange={(e) => setName(e.target.value)}
        />
      </label>
      <label className="block space-y-1">
        <span>Setup command</span>
        <input
          aria-label="Setup command"
          className="w-full rounded border border-content/10 bg-transparent px-2 py-1 font-mono"
          value={setup}
          onChange={(e) => setSetup(e.target.value)}
        />
      </label>
      <SecondaryButton disabled={setup.trim() === ctx.setup} onClick={() => void saveSetup()}>
        Save setup command
      </SecondaryButton>
      {ctx.setup ? (
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={runSetup} onChange={(e) => setRunSetup(e.target.checked)} />
          Run <code className="font-mono">{ctx.setup}</code> in the new worktree
        </label>
      ) : null}
      <SecondaryButton onClick={() => void create()}>Create worktree</SecondaryButton>
    </section>
  )
}
