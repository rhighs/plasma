import { useEffect, useState } from "react"
import type { SupercodeContextInspection } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { formatTokens } from "../model/contextUsage"

const OMITTED_STATUS: Record<SupercodeContextInspection["omitted"][number]["status"], string> = {
  pending: "still connecting",
  disabled: "disabled",
  failed: "failed to connect",
  needs_auth: "needs authentication",
}

export function ContextInspector({ inspect }: { inspect: () => Promise<SupercodeContextInspection> }) {
  const [data, setData] = useState<SupercodeContextInspection | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let current = true
    setData(null)
    setFailed(false)
    inspect().then(
      (res) => {
        if (current) setData(res)
      },
      () => {
        if (current) setFailed(true)
      },
    )
    return () => {
      current = false
    }
  }, [inspect])

  if (failed)
    return (
      <p role="alert" className="mt-1.5 text-[11px] text-red-400">
        Could not measure the context.
      </p>
    )
  if (!data)
    return (
      <p role="status" className="mt-1.5 text-[11px] text-content/50">
        Measuring context…
      </p>
    )
  return (
    <div className="mt-1.5 max-h-72 w-80 overflow-y-auto text-[11px] leading-4">
      <div className="text-content">
        {data.estimated ? "About " : ""}
        {formatTokens(data.total)} tokens in the next request
        {data.limit.context > 0 ? ` of ${formatTokens(data.limit.context)}` : ""}
      </div>
      <ul aria-label="Context contents" className="mt-1 divide-y divide-stroke">
        {data.items.map((item) => (
          <li key={`${item.category}:${item.label}:${item.source ?? ""}`} className="flex items-baseline gap-2 py-0.5">
            <span
              className="min-w-0 flex-1 truncate"
              title={item.source ? `${item.label} (${item.source})` : item.label}
            >
              {item.label}
              {item.source ? <span className="text-content/40"> · {item.source}</span> : null}
            </span>
            <span className="text-content/40">{item.category.replace("_", " ")}</span>
            <span className="w-12 text-right tabular-nums">{formatTokens(item.tokens)}</span>
          </li>
        ))}
      </ul>
      {data.omitted.length > 0 ? (
        <>
          <div className="mt-2 text-content/60">Not in context</div>
          <ul aria-label="Left out of context">
            {data.omitted.map((server) => (
              <li key={server.server} className="flex gap-2 py-0.5">
                <span className="min-w-0 flex-1 truncate">{server.server}</span>
                <span className="text-content/50">{OMITTED_STATUS[server.status]}</span>
              </li>
            ))}
          </ul>
        </>
      ) : null}
    </div>
  )
}
