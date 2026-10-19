import { useState } from "react"
import { useSupercodeWorkflows } from "../model/useSupercodeWorkflows"
import {
  runControls,
  runSummary,
  runWaitingReason,
  stepEvidence,
  stepIdentity,
  stepTree,
} from "../model/supercodeWorkflow"

export function SupercodeWorkflowPanel({ sessionID }: { sessionID: string }) {
  const wf = useSupercodeWorkflows(sessionID)
  const [open, setOpen] = useState<string>()
  const [collapsed, setCollapsed] = useState(false)
  if (wf.runs.length === 0) return null
  const detail = wf.detail
  const run = detail?.run
  const steps = detail?.steps ?? []
  const summary = run ? runSummary(run, steps) : undefined
  const waiting = run ? runWaitingReason(run, steps) : undefined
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
      {collapsed || !run || !summary ? null : (
        <div className="mt-2 space-y-1">
          <div role="status" data-run-status={run.status}>
            {run.status} · {summary.completed}/{summary.total} steps completed
            {summary.failed ? ` · ${summary.failed} failed` : ""}
            {summary.partial ? " · partial result" : ""}
            {waiting ? ` · ${waiting}` : ""}
            {run.error ? ` · ${run.error}` : ""}
          </div>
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
