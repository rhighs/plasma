import { useEffect, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import {
  createSupercodeTransport,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  beatPane,
  claimPane,
  focusPane,
  loadPanes,
  localPaneStore,
  redockPane,
  releasePane,
  savePanes,
  type PaneStore,
} from "../model/paneOwnership"
import { ServerTerminalPane } from "./ServerTerminalPane"

export type DetachedParams = { ptyID: string; sessionID: string; owner: string; home: string }

export function detachedParams(search: string): DetachedParams | undefined {
  const q = new URLSearchParams(search)
  const ptyID = q.get("detached-terminal")
  const sessionID = q.get("session")
  const owner = q.get("owner")
  const home = q.get("home")
  if (!ptyID || !sessionID || !owner || !home) return undefined
  return { ptyID, sessionID, owner, home }
}

export function DetachedTerminal({
  params,
  transport,
  store,
  close = () => window.close(),
  now = Date.now,
}: {
  params: DetachedParams
  transport?: Pick<SupercodeTransport, "terminals">
  store?: PaneStore
  close?: () => void
  now?: () => number
}) {
  const [t] = useState(() => transport ?? createSupercodeTransport())
  const [paneStore] = useState(() => store ?? localPaneStore(window.localStorage))
  const [owned, setOwned] = useState(() => loadPanes(paneStore)[params.ptyID]?.owner === params.owner)

  useEffect(() => {
    const check = () => {
      const entry = loadPanes(paneStore)[params.ptyID]
      const mine = entry?.owner === params.owner
      setOwned(mine)
      if (!mine) close()
    }
    const beat = window.setInterval(() => {
      const cur = loadPanes(paneStore)
      if (cur[params.ptyID]?.owner !== params.owner) return check()
      savePanes(paneStore, beatPane(cur, params.ptyID, params.owner, now()))
    }, 2000)
    const leave = () => {
      const cur = loadPanes(paneStore)
      if (cur[params.ptyID]?.owner !== params.owner) return
      savePanes(paneStore, releasePane(cur, params.ptyID, params.owner))
    }
    window.addEventListener("storage", check)
    window.addEventListener("pagehide", leave)
    return () => {
      window.clearInterval(beat)
      window.removeEventListener("storage", check)
      window.removeEventListener("pagehide", leave)
    }
  }, [paneStore, params.ptyID, params.owner, close, now])

  const redock = () => {
    savePanes(paneStore, redockPane(loadPanes(paneStore), params.ptyID, params.home, now()))
    close()
  }

  const reclaim = () => {
    const res = claimPane(loadPanes(paneStore), params, params.owner, now(), "detached")
    if (!res.ok) return
    savePanes(paneStore, res.reg)
    setOwned(true)
  }

  if (!owned)
    return (
      <main className="space-y-3 p-4 text-[12px]">
        <p role="alert">This terminal is open in another window.</p>
        <SecondaryButton onClick={reclaim}>Take over here</SecondaryButton>
      </main>
    )

  return (
    <main aria-label="Detached terminal" className="space-y-3 p-4 text-[12px]">
      <SecondaryButton onClick={redock}>Re-dock</SecondaryButton>
      <ServerTerminalPane
        ptyID={params.ptyID}
        api={t.terminals}
        onFocus={() => savePanes(paneStore, focusPane(loadPanes(paneStore), params.ptyID, params.owner))}
      />
    </main>
  )
}
