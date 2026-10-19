export type PaneState = "docked" | "detached"

export type PaneEntry = {
  ptyID: string
  sessionID: string
  state: PaneState
  owner: string | null
  focused: boolean
  beat: number
}

export type PaneRegistry = Record<string, PaneEntry>

export type PaneStore = { read(): string | null; write(val: string): void }

export const PANE_TTL_MS = 6000
export const PANE_STORE_KEY = "supercode:detached-panes"

export function localPaneStore(storage: Storage): PaneStore {
  return {
    read: () => storage.getItem(PANE_STORE_KEY),
    write: (val) => storage.setItem(PANE_STORE_KEY, val),
  }
}

export function loadPanes(store: PaneStore): PaneRegistry {
  try {
    const raw = store.read()
    const val: unknown = raw ? JSON.parse(raw) : {}
    if (typeof val !== "object" || val === null) return {}
    return Object.fromEntries(Object.entries(val).filter((e): e is [string, PaneEntry] => isEntry(e[1])))
  } catch {
    return {}
  }
}

export function savePanes(store: PaneStore, reg: PaneRegistry) {
  try {
    store.write(JSON.stringify(reg))
  } catch {
    return
  }
}

export function live(entry: PaneEntry | undefined, now: number) {
  return !!entry?.owner && now - entry.beat < PANE_TTL_MS
}

export type ClaimResult = { ok: true; reg: PaneRegistry } | { ok: false; owner: string }

export function claimPane(
  reg: PaneRegistry,
  pane: { ptyID: string; sessionID: string },
  owner: string,
  now: number,
  state: PaneState = "docked",
): ClaimResult {
  const cur = reg[pane.ptyID]
  if (cur?.owner && cur.owner !== owner && live(cur, now)) return { ok: false, owner: cur.owner }
  const entry: PaneEntry = {
    ptyID: pane.ptyID,
    sessionID: pane.sessionID,
    state,
    owner,
    focused: cur?.owner === owner ? cur.focused : false,
    beat: now,
  }
  return { ok: true, reg: { ...reg, [pane.ptyID]: entry } }
}

export function beatPane(reg: PaneRegistry, ptyID: string, owner: string, now: number): PaneRegistry {
  const cur = reg[ptyID]
  if (cur?.owner !== owner) return reg
  return { ...reg, [ptyID]: { ...cur, beat: now } }
}

export function releasePane(reg: PaneRegistry, ptyID: string, owner: string): PaneRegistry {
  const cur = reg[ptyID]
  if (cur?.owner !== owner) return reg
  return { ...reg, [ptyID]: { ...cur, state: "docked", owner: null, focused: false } }
}

export function detachPane(reg: PaneRegistry, ptyID: string, from: string, to: string, now: number): ClaimResult {
  const cur = reg[ptyID]
  if (cur?.owner !== from) return { ok: false, owner: cur?.owner ?? "" }
  return { ok: true, reg: { ...reg, [ptyID]: { ...cur, state: "detached", owner: to, focused: false, beat: now } } }
}

export function redockPane(reg: PaneRegistry, ptyID: string, to: string, now: number): PaneRegistry {
  const cur = reg[ptyID]
  if (!cur) return reg
  return { ...reg, [ptyID]: { ...cur, state: "docked", owner: to, beat: now } }
}

export function focusPane(reg: PaneRegistry, ptyID: string, owner: string): PaneRegistry {
  const cur = reg[ptyID]
  if (cur?.owner !== owner) return reg
  return { ...reg, [ptyID]: { ...cur, focused: true } }
}

export function ownedBy(reg: PaneRegistry, owner: string) {
  return Object.values(reg).filter((e) => e.owner === owner)
}

export function reclaimable(reg: PaneRegistry, now: number) {
  return Object.values(reg).filter((e) => e.state === "detached" && !live(e, now))
}

function isEntry(val: unknown): val is PaneEntry {
  if (typeof val !== "object" || val === null) return false
  return (
    "ptyID" in val &&
    typeof val.ptyID === "string" &&
    "sessionID" in val &&
    typeof val.sessionID === "string" &&
    "state" in val &&
    (val.state === "docked" || val.state === "detached") &&
    "owner" in val &&
    (val.owner === null || typeof val.owner === "string") &&
    "focused" in val &&
    typeof val.focused === "boolean" &&
    "beat" in val &&
    typeof val.beat === "number"
  )
}
