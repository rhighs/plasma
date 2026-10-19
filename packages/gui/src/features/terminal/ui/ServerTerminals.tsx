import { useCallback, useEffect, useRef, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import {
  createSupercodeTransport,
  type SupercodeTerminal,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  beatPane,
  claimPane,
  detachPane,
  focusPane,
  live,
  loadPanes,
  localPaneStore,
  redockPane,
  releasePane,
  savePanes,
  type PaneRegistry,
  type PaneStore,
} from "../model/paneOwnership"
import { ServerTerminalPane } from "./ServerTerminalPane"

export type TerminalTransport = Pick<SupercodeTransport, "terminals" | "conversations">

export function popOutUrl(base: string, pane: { ptyID: string; sessionID: string }, owner: string, home: string) {
  const url = new URL(base)
  url.search = ""
  url.hash = ""
  url.searchParams.set("detached-terminal", pane.ptyID)
  url.searchParams.set("session", pane.sessionID)
  url.searchParams.set("owner", owner)
  url.searchParams.set("home", home)
  return url.toString()
}

export function ServerTerminals({
  directory,
  transport,
  store,
  owner,
  openWindow,
  now = Date.now,
}: {
  directory?: string
  transport?: TerminalTransport
  store?: PaneStore
  owner?: string
  openWindow?: (url: string) => boolean
  now?: () => number
}) {
  const [t] = useState(() => transport ?? createSupercodeTransport())
  const [paneStore] = useState(() => store ?? localPaneStore(window.localStorage))
  const [self] = useState(() => owner ?? crypto.randomUUID())
  const open = openWindow ?? ((url: string) => window.open(url, "_blank", "popup") !== null)
  const [terms, setTerms] = useState<SupercodeTerminal[]>([])
  const [reg, setReg] = useState<PaneRegistry>(() => loadPanes(paneStore))
  const [error, setError] = useState("")
  const regRef = useRef(reg)

  const mutate = useCallback(
    (fn: (cur: PaneRegistry) => PaneRegistry) => {
      const next = fn(loadPanes(paneStore))
      savePanes(paneStore, next)
      regRef.current = next
      setReg(next)
    },
    [paneStore],
  )

  const load = useCallback(async () => {
    if (!directory) return
    try {
      const sessions = await t.conversations.rootSessions(directory)
      setTerms((await Promise.all(sessions.map((s) => t.terminals.list(s.id)))).flat())
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load terminals")
    }
  }, [t, directory])

  useEffect(() => {
    void load()
  }, [load])

  useEffect(() => {
    const sync = () => {
      const cur = loadPanes(paneStore)
      regRef.current = cur
      setReg(cur)
    }
    const beat = window.setInterval(() => {
      const owned = Object.values(loadPanes(paneStore)).filter((e) => e.owner === self)
      if (owned.length === 0) return sync()
      mutate((cur) => owned.reduce((acc, e) => beatPane(acc, e.ptyID, self, now()), cur))
    }, 2000)
    window.addEventListener("storage", sync)
    return () => {
      window.clearInterval(beat)
      window.removeEventListener("storage", sync)
    }
  }, [paneStore, self, mutate, now])

  useEffect(() => {
    const release = () =>
      savePanes(
        paneStore,
        Object.values(loadPanes(paneStore))
          .filter((e) => e.owner === self && e.state === "docked")
          .reduce((acc, e) => releasePane(acc, e.ptyID, self), loadPanes(paneStore)),
      )
    window.addEventListener("pagehide", release)
    return () => window.removeEventListener("pagehide", release)
  }, [paneStore, self])

  const claim = (term: SupercodeTerminal) => {
    setError("")
    const res = claimPane(loadPanes(paneStore), { ptyID: term.id, sessionID: term.sessionID }, self, now())
    if (!res.ok) return setError(`${term.title} is open in another window. Re-dock it here to take it over.`)
    savePanes(paneStore, res.reg)
    regRef.current = res.reg
    setReg(res.reg)
  }

  const popOut = (term: SupercodeTerminal) => {
    setError("")
    const popup = crypto.randomUUID()
    const res = detachPane(loadPanes(paneStore), term.id, self, popup, now())
    if (!res.ok) return setError(`${term.title} is not open here.`)
    if (!open(popOutUrl(window.location.href, { ptyID: term.id, sessionID: term.sessionID }, popup, self)))
      return setError("The browser blocked the new window. Allow pop-ups to detach a terminal.")
    savePanes(paneStore, res.reg)
    regRef.current = res.reg
    setReg(res.reg)
  }

  const entryOf = (term: SupercodeTerminal) => reg[term.id]

  return (
    <section aria-label="Server terminals" className="space-y-3 rounded-xl border border-content/10 p-4 text-[12px]">
      <div className="flex items-center justify-between">
        <h3 className="font-medium text-content">Server terminals</h3>
        <SecondaryButton onClick={() => void load()}>Refresh</SecondaryButton>
      </div>
      {error ? (
        <p role="alert" className="text-red-400">
          {error}
        </p>
      ) : null}
      {terms.length === 0 ? <p className="text-content/55">No server terminals for this project.</p> : null}
      <ul className="space-y-3">
        {terms.map((term) => {
          const entry = entryOf(term)
          const mine = entry?.owner === self
          const elsewhere = !!entry?.owner && !mine && live(entry, now())
          return (
            <li key={term.id} aria-label={term.title} className="space-y-2">
              <div className="flex items-center justify-between gap-3">
                <span className="truncate text-content" title={term.cwd}>
                  {term.title}
                  <span className="text-content/55">
                    {" "}
                    {mine
                      ? "open here"
                      : elsewhere
                        ? "detached in another window"
                        : entry?.state === "detached"
                          ? "detached window closed"
                          : "not open"}
                  </span>
                </span>
                <span className="flex gap-3">
                  {mine && entry.state === "docked" ? (
                    <>
                      <SecondaryButton onClick={() => popOut(term)}>Pop out</SecondaryButton>
                      <SecondaryButton onClick={() => mutate((cur) => releasePane(cur, term.id, self))}>
                        Close
                      </SecondaryButton>
                    </>
                  ) : null}
                  {elsewhere ? (
                    <SecondaryButton onClick={() => mutate((cur) => redockPane(cur, term.id, self, now()))}>
                      Re-dock
                    </SecondaryButton>
                  ) : null}
                  {!mine && !elsewhere ? <SecondaryButton onClick={() => claim(term)}>Open</SecondaryButton> : null}
                </span>
              </div>
              {mine && entry.state === "docked" ? (
                <ServerTerminalPane
                  ptyID={term.id}
                  api={t.terminals}
                  onFocus={() => mutate((cur) => focusPane(cur, term.id, self))}
                />
              ) : null}
            </li>
          )
        })}
      </ul>
    </section>
  )
}
