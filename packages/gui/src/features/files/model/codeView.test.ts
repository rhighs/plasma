import { createHash } from "node:crypto"
import type { CodeviewAckInput, CodeviewCommand } from "@supercode/client"
import { describe, expect, it } from "vitest"
import { createCodeViewController, fileRevision, type CodeViewLayout } from "./codeView"

type Op = CodeviewCommand["data"]["ops"][number]

const cmd = (commandID: string, ops: Op[], reason?: string): CodeviewCommand => ({
  id: `evt_${commandID}`,
  created: 0,
  type: "codeview.command",
  data: { commandID, sessionID: "ses_1", ops, ...(reason ? { reason } : {}) },
})

const open = (path: string, revision = "r1", extra: Partial<Extract<Op, { action: "open" }>> = {}): Op => ({
  action: "open",
  anchor: { path, line: 3, revision },
  ...extra,
})

function workspace(initial: CodeViewLayout = { paths: ["/p/user.ts"], active: "/p/user.ts" }) {
  const state = { paths: [...initial.paths], active: initial.active, dirty: new Set<string>(), typing: false }
  const revisions = new Map<string, string>([
    ["/p/a.ts", "r1"],
    ["/p/b.ts", "r1"],
  ])
  const acks: CodeviewAckInput[] = []
  const focused: boolean[] = []
  const ctl = createCodeViewController({
    delayMs: 0,
    readRevision: async (path) => revisions.get(path),
    isDirty: (path) => state.dirty.has(path),
    isTyping: () => state.typing,
    layout: () => ({ paths: [...state.paths], ...(state.active ? { active: state.active } : {}) }),
    open: (op, focus) => {
      focused.push(focus)
      if (!state.paths.includes(op.anchor.path)) state.paths.push(op.anchor.path)
      state.active = op.anchor.path
    },
    activate: (path) => {
      if (!state.paths.includes(path)) state.paths.push(path)
      state.active = path
    },
    close: (paths) => {
      state.paths = state.paths.filter((path) => !paths.includes(path))
      if (state.active && !state.paths.includes(state.active)) state.active = state.paths.at(-1)
    },
    ack: (ack) => void acks.push(ack),
  })
  return { ctl, state, revisions, acks, focused }
}

describe("code view controller", () => {
  it("opens the anchored file, acknowledges applied, exposes why, and restores the previous layout", async () => {
    const w = workspace()
    w.ctl.handle(cmd("c1", [open("/p/a.ts")], "tracing the bug"))
    await w.ctl.flush()
    expect(w.state).toMatchObject({ paths: ["/p/user.ts", "/p/a.ts"], active: "/p/a.ts" })
    expect(w.acks).toEqual([{ commandID: "c1", outcome: "applied" }])
    expect(w.ctl.getState()).toMatchObject({ canRestore: true, reason: "tracing the bug", shown: "/p/a.ts" })

    expect(w.ctl.restore()).toBe(true)
    expect(w.state).toMatchObject({ paths: ["/p/user.ts"], active: "/p/user.ts" })
    expect(w.ctl.getState()).toMatchObject({ canRestore: false })
    expect(w.ctl.restore()).toBe(false)
  })

  it("rejects a stale anchor without opening anything, including the rest of the batch", async () => {
    const w = workspace()
    w.revisions.set("/p/b.ts", "changed")
    w.ctl.handle(cmd("c1", [open("/p/a.ts"), open("/p/b.ts", "r1", { placement: "split" })]))
    await w.ctl.flush()
    expect(w.state.paths).toEqual(["/p/user.ts"])
    expect(w.acks).toEqual([
      { commandID: "c1", outcome: "rejected", reason: "/p/b.ts changed since the agent read it" },
    ])
    w.revisions.delete("/p/a.ts")
    w.ctl.handle(cmd("c2", [open("/p/a.ts")]))
    await w.ctl.flush()
    expect(w.acks[1]).toMatchObject({ commandID: "c2", outcome: "rejected" })
  })

  it("defers while pinned or not following and applies again once the user releases it", async () => {
    const w = workspace()
    w.ctl.setPinned(true)
    w.ctl.handle(cmd("c1", [open("/p/a.ts")]))
    await w.ctl.flush()
    w.ctl.setPinned(false)
    w.ctl.setFollow(false)
    w.ctl.handle(cmd("c2", [open("/p/a.ts")]))
    await w.ctl.flush()
    expect(w.acks).toEqual([
      { commandID: "c1", outcome: "deferred", reason: "The code panel is pinned" },
      { commandID: "c2", outcome: "deferred", reason: "Follow agent is off" },
    ])
    expect(w.state.paths).toEqual(["/p/user.ts"])
    w.ctl.setFollow(true)
    w.ctl.handle(cmd("c3", [open("/p/a.ts")]))
    await w.ctl.flush()
    expect(w.acks[2]).toEqual({ commandID: "c3", outcome: "applied" })
  })

  it("never replaces or closes a file with unsaved edits", async () => {
    const w = workspace({ paths: ["/p/a.ts"], active: "/p/a.ts" })
    w.state.dirty.add("/p/a.ts")
    w.ctl.handle(cmd("c1", [open("/p/a.ts")]))
    w.ctl.handle(cmd("c2", [{ action: "close", path: "/p/a.ts" }]))
    await w.ctl.flush()
    expect(w.acks.map((ack) => [ack.commandID, ack.outcome])).toEqual([
      ["c1", "deferred"],
      ["c2", "deferred"],
    ])
    expect(w.state.paths).toEqual(["/p/a.ts"])
  })

  it("restores a file the agent closed", async () => {
    const w = workspace({ paths: ["/p/user.ts", "/p/a.ts"], active: "/p/a.ts" })
    w.ctl.handle(cmd("c1", [{ action: "close", path: "/p/a.ts" }]))
    await w.ctl.flush()
    expect(w.state.paths).toEqual(["/p/user.ts"])
    expect(w.ctl.getState().canRestore).toBe(true)
    expect(w.ctl.restore()).toBe(true)
    expect(w.state).toMatchObject({ paths: ["/p/user.ts", "/p/a.ts"], active: "/p/a.ts" })
    expect(w.ctl.restore()).toBe(false)
  })

  it("does not ask for focus while the user is typing and restore keeps edited files", async () => {
    const w = workspace()
    w.state.typing = true
    w.ctl.handle(cmd("c1", [open("/p/a.ts", "r1", { focus: true })]))
    await w.ctl.flush()
    w.state.typing = false
    w.ctl.handle(cmd("c2", [open("/p/b.ts", "r1", { focus: true, placement: "split" })]))
    await w.ctl.flush()
    expect(w.focused).toEqual([false, true])
    w.state.dirty.add("/p/a.ts")
    w.ctl.restore()
    expect(w.state.paths).toContain("/p/a.ts")
  })

  it("coalesces rapid replace opens into the last visible change but acknowledges every command", async () => {
    const w = workspace()
    w.ctl.handle(cmd("c1", [open("/p/a.ts")]))
    w.ctl.handle(cmd("c2", [open("/p/b.ts")]))
    await w.ctl.flush()
    expect(w.state.paths).toEqual(["/p/user.ts", "/p/b.ts"])
    expect(w.acks.map((ack) => ack.commandID)).toEqual(["c1", "c2"])
    expect(w.focused).toHaveLength(1)
  })

  it("keeps splits from coalescing away and processes a restore op from the agent", async () => {
    const w = workspace()
    w.ctl.handle(cmd("c1", [open("/p/a.ts", "r1", { placement: "split" })]))
    w.ctl.handle(cmd("c2", [open("/p/b.ts", "r1", { placement: "split" })]))
    await w.ctl.flush()
    expect(w.state.paths).toEqual(["/p/user.ts", "/p/a.ts", "/p/b.ts"])
    w.ctl.handle(cmd("c3", [{ action: "restore" }]))
    await w.ctl.flush()
    expect(w.state.paths).toEqual(["/p/user.ts", "/p/a.ts"])
    expect(w.acks.at(-1)).toEqual({ commandID: "c3", outcome: "applied" })
  })

  it("notifies subscribers when the user toggles follow and pin", () => {
    const w = workspace()
    const seen: boolean[] = []
    const off = w.ctl.subscribe(() => seen.push(w.ctl.getState().pinned))
    w.ctl.setPinned(true)
    off()
    w.ctl.setPinned(false)
    expect(seen).toEqual([true])
  })
})

describe("fileRevision", () => {
  it("matches the server's sha256 prefix for the same text", async () => {
    const text = "const a = 1\nπ\n"
    expect(await fileRevision(text)).toBe(createHash("sha256").update(text).digest("hex").slice(0, 16))
  })
})
