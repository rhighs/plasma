import { useState } from "react"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { useSupercodeWorkflows } from "../model/useSupercodeWorkflows"
import { SupercodeWorkflowDesigner } from "./SupercodeWorkflowDesigner"
import {
  approvalForms,
  approvalMessage,
  runControls,
  runSummary,
  runWaitingReason,
  stepEvidence,
  stepIdentity,
  stepTree,
} from "../model/supercodeWorkflow"

export function SupercodeWorkflowPanel({
  sessionID,
  transport,
}: {
  sessionID: string
  transport?: SupercodeTransport
}) {
  const wf = useSupercodeWorkflows(sessionID, transport)
  const [open, setOpen] = useState<string>()
  const [collapsed, setCollapsed] = useState(false)
  const [designing, setDesigning] = useState(false)
  const [name, setName] = useState("")
  const [input, setInput] = useState("")
  if (wf.runs.length === 0 && wf.definitions.length === 0 && !designing)
    return (
      <section
        aria-label="Workflow runs"
        className="mx-auto flex w-full max-w-4xl shrink-0 items-center gap-2 border-t border-current/10 px-3 py-1 text-[12px]"
      >
        <span className="opacity-70">Workflows (0)</span>
        <button
          type="button"
          aria-pressed={false}
          onClick={() => setDesigning(true)}
          className="rounded-md border border-current/20 px-2 py-0.5"
        >
          Design
        </button>
      </section>
    )
  const detail = wf.detail
  const run = detail?.run
  const steps = detail?.steps ?? []
  const summary = run ? runSummary(run, steps) : undefined
  const waiting = run ? runWaitingReason(run, steps) : undefined
  const approvals = run ? approvalForms(wf.forms, run.id) : []
  const picked = name || wf.definitions[0]?.name || ""
  return (
    <section
      aria-label="Workflow runs"
      className="mx-auto w-full max-w-4xl shrink-0 border-t border-current/10 px-3 py-2 text-[12px]"
    >
      <div className="flex items-center gap-2">
        <button
          type="button"
          aria-expanded={!collapsed}
          onClick={() => setCollapsed((v) => !v)}
          className="font-medium"
        >
          Workflows ({wf.runs.length})
        </button>
        <button
          type="button"
          aria-pressed={designing}
          onClick={() => setDesigning((v) => !v)}
          className="rounded-md border border-current/20 px-2 py-0.5"
        >
          Design
        </button>
        {wf.stale ? <span role="status">Server unreachable, showing last known state</span> : null}
        <select
          aria-label="Workflow run"
          value={wf.selected ?? ""}
          onChange={(e) => wf.select(e.target.value)}
          className="min-w-0 flex-1 truncate bg-transparent"
        >
          {wf.runs.map((r) => (
            <option key={r.id} value={r.id}>
              {r.workflow} · {r.status} · {r.id}
            </option>
          ))}
        </select>
        {run
          ? runControls(run.status).map((action) => (
              <button
                key={action}
                type="button"
                onClick={() => void wf.act(run.id, action)}
                className="rounded-md border border-current/20 px-2 py-0.5"
              >
                {action}
              </button>
            ))
          : null}
      </div>
      {collapsed || wf.definitions.length === 0 ? null : (
        <form
          aria-label="Start a workflow"
          className="mt-2 flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            void wf.launch(picked, input).then((ok) => (ok ? setInput("") : undefined))
          }}
        >
          <select
            aria-label="Saved workflow"
            value={picked}
            onChange={(e) => setName(e.target.value)}
            className="min-w-0 bg-transparent"
          >
            {wf.definitions.map((d) => (
              <option key={d.name} value={d.name}>
                {d.name} · {d.source}
              </option>
            ))}
          </select>
          <input
            aria-label="Workflow input"
            value={input}
            onChange={(e) => setInput(e.target.value)}
            placeholder="Input (optional)"
            className="min-w-0 flex-1 rounded-md border border-current/20 bg-transparent px-2 py-0.5"
          />
          <button type="submit" className="rounded-md border border-current/20 px-2 py-0.5">
            Start
          </button>
        </form>
      )}
      {wf.error && !run ? <div role="alert">{wf.error}</div> : null}
      {designing ? (
        <SupercodeWorkflowDesigner
          sessionID={sessionID}
          {...(transport ? { transport } : {})}
          steps={steps}
          stale={wf.stale}
          {...(run ? { runWorkflow: run.workflow } : {})}
        />
      ) : null}
      {collapsed || !run || !summary ? null : (
        <div className="mt-2 space-y-1">
          <div role="status" data-run-status={run.status}>
            {run.status} · {summary.completed}/{summary.total} steps completed
            {summary.failed ? ` · ${summary.failed} failed` : ""}
            {summary.partial ? " · partial result" : ""}
            {waiting ? ` · ${waiting}` : ""}
            {run.error ? ` · ${run.error}` : ""}
          </div>
          {approvals.map((form) => (
            <div
              key={form.id}
              role="group"
              aria-label={`Approval ${form.title}`}
              className="rounded-md border border-current/20 p-2"
            >
              <div className="font-medium">{form.title}</div>
              <div className="text-content/70">{approvalMessage(form)}</div>
              <div className="mt-1 flex gap-2">
                <button
                  type="button"
                  onClick={() => void wf.decide(form, "approve")}
                  className="rounded-md border border-current/20 px-2 py-0.5"
                >
                  Approve
                </button>
                <button
                  type="button"
                  onClick={() => void wf.decide(form, "reject")}
                  className="rounded-md border border-current/20 px-2 py-0.5"
                >
                  Reject
                </button>
              </div>
            </div>
          ))}
          <ul className="space-y-0.5">
            {stepTree(steps).map((node) => {
              const id = stepIdentity(node.step)
              const evidence = stepEvidence(node.step)
              return (
                <li key={node.step.id} style={{ paddingLeft: node.depth * 12 }}>
                  <button
                    type="button"
                    aria-expanded={open === node.step.id}
                    onClick={() => setOpen(open === node.step.id ? undefined : node.step.id)}
                    className="text-left"
                  >
                    [{node.step.state}] {node.step.title}
                    {node.retried ? ` (attempt ${node.step.attempt})` : ""}
                    {node.needsApproval ? " · needs approval" : ""}
                  </button>
                  {open === node.step.id ? (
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
                  ) : null}
                </li>
              )
            })}
          </ul>
          {wf.error ? <div role="alert">{wf.error}</div> : null}
        </div>
      )}
    </section>
  )
}
