import { useState } from "react"
import { ownership, readiness, readinessText } from "../model/browserPane"
import { useBrowserPane } from "../model/useBrowserPane"

export function BrowserPane({ sessionID }: { sessionID: string }) {
  const [open, setOpen] = useState(false)
  const [url, setUrl] = useState("")
  const [target, setTarget] = useState<number>()
  const pane = useBrowserPane(sessionID, open)
  const state = pane.status ? readiness(pane.status) : undefined
  const selected = pane.pages.find((page) => page.id === target)
  return (
    <section
      aria-label="Browser"
      className="mx-auto w-full max-w-4xl shrink-0 border-t border-current/10 px-3 py-2 text-[12px]"
    >
      <div className="flex items-center gap-2">
        <button type="button" aria-expanded={open} onClick={() => setOpen((v) => !v)} className="font-medium">
          Browser
        </button>
        <span role="status" className="min-w-0 flex-1 truncate text-content/70">
          {pane.reachable ? (state ? readinessText(state) : "Checking the browser bridge") : "Server unreachable"}
        </span>
        {open ? (
          <button
            type="button"
            onClick={() => void pane.refresh()}
            className="rounded-md border border-current/20 px-2 py-0.5"
          >
            Refresh
          </button>
        ) : null}
      </div>
      {open && state === "ready" ? (
        <div className="mt-2 space-y-2">
          <form
            className="flex items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              void pane.navigate(url, selected)
            }}
          >
            <input
              aria-label="Address"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder={selected ? "Navigate the selected tab" : "Open in a new tab"}
              className="min-w-0 flex-1 rounded-md border border-current/20 bg-transparent px-2 py-0.5"
            />
            <button type="submit" disabled={pane.busy} className="rounded-md border border-current/20 px-2 py-0.5">
              Go
            </button>
            <button
              type="button"
              disabled={pane.busy}
              onClick={() => void pane.capture(selected)}
              className="rounded-md border border-current/20 px-2 py-0.5"
            >
              Screenshot
            </button>
          </form>
          <ul className="space-y-0.5">
            {pane.pages.map((page) => {
              const owner = ownership(page, sessionID)
              return (
                <li key={page.id}>
                  <button
                    type="button"
                    aria-pressed={target === page.id}
                    disabled={owner === "other"}
                    onClick={() => setTarget(target === page.id ? undefined : page.id)}
                    className="w-full truncate text-left"
                  >
                    {owner === "session" ? "This session" : owner === "other" ? "Another session" : "Unowned"}:{" "}
                    {page.title || "(untitled)"}
                    {page.url ? ` ${page.url}` : ""}
                    {page.active ? " (active)" : ""}
                  </button>
                </li>
              )
            })}
          </ul>
          {pane.shot ? (
            <img
              alt={`Screenshot of tab ${pane.shot.tabId}`}
              src={pane.shot.src}
              className="max-h-80 rounded-md border border-current/10"
            />
          ) : null}
        </div>
      ) : null}
      {pane.error ? <div role="alert">{pane.error}</div> : null}
    </section>
  )
}
