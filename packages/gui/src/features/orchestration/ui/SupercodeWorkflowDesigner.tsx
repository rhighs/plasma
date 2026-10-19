import type { WorkflowDesign, WorkflowStep1 } from "@supercode/client"
import { useState } from "react"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  addTask,
  designDirty,
  designGraph,
  emptyDesign,
  nodeWhy,
  patchTask,
  removeTask,
  reviseDesign,
  saveDesign,
  setTaskGate,
} from "../model/supercodeDesign"
import { stepEvidence, stepIdentity } from "../model/supercodeWorkflow"
import { useSupercodeDesigns } from "../model/useSupercodeDesigns"

type Props = {
  sessionID: string
  steps: readonly WorkflowStep1[]
  runWorkflow?: string
  stale: boolean
  transport?: SupercodeTransport
}

const FIELD = "w-full rounded-md border border-current/20 bg-transparent px-2 py-1"

export function SupercodeWorkflowDesigner({ sessionID, steps, runWorkflow, stale, transport }: Props) {
  const store = useSupercodeDesigns(sessionID, transport)
  const [draft, setDraft] = useState<WorkflowDesign>()
  const [proposal, setProposal] = useState<WorkflowDesign>()
  const [instruction, setInstruction] = useState("")
  const [picked, setPicked] = useState<string>()
  const [msg, setMsg] = useState<{ tone: "error" | "info"; text: string }>()
  const [busy, setBusy] = useState(false)
  const [newName, setNewName] = useState("")

  const saved = store.designs.find((d) => d.name === draft?.name)
  const live = draft && runWorkflow === draft.name ? steps : []
  const graph = draft ? designGraph(draft, live, stale || store.stale) : undefined
  const node = graph?.nodes.find((n) => n.task.id === picked)
  const dirty = draft ? designDirty(saved, draft) : false

  const open = (name: string) => {
    setDraft(store.designs.find((d) => d.name === name))
    setProposal(undefined)
    setPicked(undefined)
    setMsg(undefined)
  }

  const propose = async () => {
    setBusy(true)
    setMsg(undefined)
    const out = await reviseDesign(store.transport, {
      sessionID,
      instruction,
      ...(draft ? { design: draft } : {}),
    })
    setBusy(false)
    if (out.kind === "ok") {
      setProposal(out.design)
      setInstruction("")
      return
    }
    setMsg({ tone: "error", text: out.message })
  }

  const save = async () => {
    if (!draft) return
    setBusy(true)
    setMsg(undefined)
    const out = await saveDesign(store.transport, { sessionID, design: draft })
    setBusy(false)
    if (out.kind === "ok") {
      setDraft(out.design)
      setMsg({ tone: "info", text: `Saved revision ${out.design.revision}` })
      await store.reload()
      return
    }
    setMsg({
      tone: "error",
      text: out.kind === "conflict" ? `${out.message}. Reopen the workflow to load the latest.` : out.message,
    })
  }

  const edit = (fn: (d: WorkflowDesign) => WorkflowDesign) => setDraft((d) => (d ? fn(d) : d))

  return (
    <section aria-label="Workflow designer" className="mt-2 space-y-2 border-t border-current/10 pt-2">
      <div className="flex flex-wrap items-center gap-2">
        <select
          aria-label="Workflow design"
          value={draft?.name ?? ""}
          onChange={(e) => open(e.target.value)}
          className="min-w-0 flex-1 bg-transparent"
        >
          <option value="">Pick a design</option>
          {store.designs.map((d) => (
            <option key={d.name} value={d.name}>
              {d.name} · revision {d.revision}
            </option>
          ))}
        </select>
        <form
          className="flex items-center gap-1"
          onSubmit={(e) => {
            e.preventDefault()
            const name = newName.trim()
            if (!name) return
            setDraft(emptyDesign(name))
            setNewName("")
            setProposal(undefined)
            setPicked(undefined)
            setMsg(undefined)
          }}
        >
          <input
            aria-label="New design name"
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            placeholder="New design name"
            className={`${FIELD} w-36`}
          />
          <button type="submit" className="rounded-md border border-current/20 px-2 py-0.5">
            New design
          </button>
        </form>
        {draft ? (
          <button
            type="button"
            disabled={busy || !dirty}
            onClick={() => void save()}
            className="rounded-md border border-current/20 px-2 py-0.5 disabled:opacity-50"
          >
            Save revision
          </button>
        ) : null}
        {store.stale ? <span role="status">Server unreachable, showing last known designs</span> : null}
      </div>

      <form
        className="flex flex-wrap items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          void propose()
        }}
      >
        <input
          aria-label="Describe a workflow change"
          value={instruction}
          onChange={(e) => setInstruction(e.target.value)}
          placeholder={draft ? "Ask for a change, e.g. add a second reviewer" : "Describe the workflow you want"}
          className={`${FIELD} min-w-0 flex-1`}
        />
        <button
          type="submit"
          disabled={busy}
          className="rounded-md border border-current/20 px-2 py-0.5 disabled:opacity-50"
        >
          Propose
        </button>
      </form>

      {msg ? <div role={msg.tone === "error" ? "alert" : "status"}>{msg.text}</div> : null}

      {proposal ? (
        <div role="group" aria-label="Proposed revision" className="rounded-md border border-current/20 p-2">
          <div className="font-medium">Proposed change, not saved</div>
          <div>
            {proposal.name}: {proposal.tasks.length} tasks, {proposal.roles.length} roles
            {draft ? ` (was ${draft.tasks.length} tasks)` : ""}
          </div>
          <div className="mt-1 flex gap-2">
            <button
              type="button"
              onClick={() => {
                setDraft(proposal)
                setProposal(undefined)
                setPicked(undefined)
              }}
              className="rounded-md border border-current/20 px-2 py-0.5"
            >
              Apply to editor
            </button>
            <button
              type="button"
              onClick={() => setProposal(undefined)}
              className="rounded-md border border-current/20 px-2 py-0.5"
            >
              Discard
            </button>
          </div>
        </div>
      ) : null}

      {draft && graph ? (
        <div className="flex flex-col gap-3 md:flex-row">
          <ol aria-label="Workflow graph" className="flex min-w-0 flex-1 flex-col gap-2 overflow-x-auto md:flex-row">
            {graph.levels.map((level, i) => (
              <li key={i} className="min-w-40 space-y-1">
                <div className="text-content/60">Stage {i + 1}</div>
                <ul className="space-y-1">
                  {level.map((n) => (
                    <li key={n.task.id}>
                      <button
                        type="button"
                        aria-pressed={picked === n.task.id}
                        onClick={() => setPicked(n.task.id)}
                        data-node-state={n.state}
                        className="w-full rounded-md border border-current/20 px-2 py-1 text-left"
                      >
                        <div>
                          [{n.state}] {n.task.title}
                        </div>
                        <div className="text-content/60">
                          {n.role}
                          {n.task.gate ? ` · ${n.task.gate.kind} gate` : ""}
                          {n.attempts.length > 1 ? ` · ${n.attempts.length} attempts` : ""}
                        </div>
                        {n.task.dependsOn.length ? (
                          <div className="text-content/60">after {n.task.dependsOn.join(", ")}</div>
                        ) : null}
                        {nodeWhy(n) ? <div>{nodeWhy(n)}</div> : null}
                      </button>
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ol>
          <div className="min-w-0 space-y-2 md:w-72">
            <button
              type="button"
              onClick={() => {
                edit(addTask)
              }}
              className="rounded-md border border-current/20 px-2 py-0.5"
            >
              Add task
            </button>
            {node ? (
              <div role="group" aria-label={`Task ${node.task.id}`} className="space-y-1">
                <label className="block">
                  Title
                  <input
                    value={node.task.title}
                    onChange={(e) => edit((d) => patchTask(d, node.task.id, { title: e.target.value }))}
                    className={FIELD}
                  />
                </label>
                <label className="block">
                  Prompt
                  <textarea
                    value={node.task.prompt}
                    rows={3}
                    onChange={(e) => edit((d) => patchTask(d, node.task.id, { prompt: e.target.value }))}
                    className={FIELD}
                  />
                </label>
                <label className="block">
                  Role
                  <select
                    value={node.task.role}
                    onChange={(e) => edit((d) => patchTask(d, node.task.id, { role: e.target.value }))}
                    className={FIELD}
                  >
                    {draft.roles.map((r) => (
                      <option key={r.id} value={r.id}>
                        {r.name}
                      </option>
                    ))}
                  </select>
                </label>
                <fieldset>
                  <legend>Depends on</legend>
                  {draft.tasks
                    .filter((t) => t.id !== node.task.id)
                    .map((t) => (
                      <label key={t.id} className="mr-2 inline-flex items-center gap-1">
                        <input
                          type="checkbox"
                          checked={node.task.dependsOn.includes(t.id)}
                          onChange={(e) =>
                            edit((d) =>
                              patchTask(d, node.task.id, {
                                dependsOn: e.target.checked
                                  ? [...node.task.dependsOn, t.id]
                                  : node.task.dependsOn.filter((x) => x !== t.id),
                              }),
                            )
                          }
                        />
                        {t.title}
                      </label>
                    ))}
                </fieldset>
                <label className="block">
                  Gate
                  <select
                    value={node.task.gate?.kind ?? ""}
                    onChange={(e) =>
                      edit((d) => setTaskGate(d, node.task.id, e.target.value as "" | "review" | "test" | "approval"))
                    }
                    className={FIELD}
                  >
                    <option value="">No gate</option>
                    <option value="review">Review</option>
                    <option value="test">Test</option>
                    <option value="approval">Approval</option>
                  </select>
                </label>
                {node.task.gate && node.task.gate.kind !== "approval" ? (
                  <div className="flex items-center gap-2">
                    <label className="flex-1">
                      Repair task
                      <select
                        value={node.task.gate.repair?.task ?? ""}
                        onChange={(e) =>
                          edit((d) =>
                            patchTask(d, node.task.id, {
                              gate: {
                                kind: node.task.gate!.kind,
                                ...(node.task.gate!.commands ? { commands: node.task.gate!.commands } : {}),
                                ...(e.target.value
                                  ? { repair: { task: e.target.value, max: node.task.gate!.repair?.max ?? 1 } }
                                  : {}),
                              },
                            }),
                          )
                        }
                        className={FIELD}
                      >
                        <option value="">No repair loop</option>
                        {node.task.dependsOn.map((id) => (
                          <option key={id} value={id}>
                            {id}
                          </option>
                        ))}
                      </select>
                    </label>
                    {node.task.gate.repair ? (
                      <label>
                        Max
                        <input
                          type="number"
                          min={1}
                          value={node.task.gate.repair.max}
                          onChange={(e) =>
                            edit((d) =>
                              patchTask(d, node.task.id, {
                                gate: {
                                  ...node.task.gate!,
                                  repair: { task: node.task.gate!.repair!.task, max: Number(e.target.value) },
                                },
                              }),
                            )
                          }
                          className={`${FIELD} w-16`}
                        />
                      </label>
                    ) : null}
                  </div>
                ) : null}
                <button
                  type="button"
                  onClick={() => {
                    edit((d) => removeTask(d, node.task.id))
                    setPicked(undefined)
                  }}
                  className="rounded-md border border-current/20 px-2 py-0.5"
                >
                  Remove task
                </button>
                <div aria-label="Task attempts" className="space-y-1">
                  {node.attempts.length === 0 ? <div>Planned, no attempt yet</div> : null}
                  {node.attempts.map((step) => {
                    const id = stepIdentity(step)
                    const evidence = stepEvidence(step)
                    return (
                      <details key={step.id}>
                        <summary>
                          [{step.state}] {step.id} · attempt {step.attempt}
                        </summary>
                        <div className="pl-3 text-content/70">
                          <div>
                            run {id.run} · step {id.step}
                            {id.task ? ` · task ${id.task}` : ""}
                          </div>
                          {evidence.length === 0 ? <div>No evidence recorded</div> : null}
                          {evidence.map((e) => (
                            <pre key={e.label} className="max-h-40 overflow-auto whitespace-pre-wrap">
                              {e.label}: {e.value}
                            </pre>
                          ))}
                        </div>
                      </details>
                    )
                  })}
                </div>
              </div>
            ) : (
              <div className="text-content/60">Pick a task to edit it or see its output</div>
            )}
          </div>
        </div>
      ) : null}
    </section>
  )
}
