import type { CodeviewCommand, CodeviewAckInput } from "@supercode/client"

type Op = CodeviewCommand["data"]["ops"][number]
type OpenOp = Extract<Op, { action: "open" }>

export type CodeViewLayout = { paths: string[]; active?: string }

export type CodeViewDeps = {
  readRevision(path: string): Promise<string | undefined>
  isDirty(path: string): boolean
  isTyping(): boolean
  layout(): CodeViewLayout
  open(op: OpenOp, focus: boolean): void
  activate(path: string): void
  close(paths: string[]): void
  ack(ack: CodeviewAckInput): void
  delayMs?: number
}

export type CodeViewState = {
  follow: boolean
  pinned: boolean
  canRestore: boolean
  reason?: string
  shown?: string
}

type Entry = { before: CodeViewLayout; opened: string[]; closed: string[] }

type Cmd = CodeviewCommand["data"]

type Plan = { cmd: Cmd; refusal?: Pick<CodeviewAckInput, "outcome" | "reason"> }

export function createCodeViewController(deps: CodeViewDeps) {
  let follow = true
  let pinned = false
  let reason: string | undefined
  let shown: string | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let queue: Cmd[] = []
  let running = Promise.resolve()
  const stack: Entry[] = []
  const listeners = new Set<() => void>()
  let state: CodeViewState = { follow, pinned, canRestore: false }

  const publish = () => {
    state = {
      follow,
      pinned,
      canRestore: stack.length > 0,
      ...(reason ? { reason } : {}),
      ...(shown ? { shown } : {}),
    }
    listeners.forEach((fn) => fn())
  }

  const plan = async (cmd: Cmd): Promise<Plan> => {
    if (pinned) return { cmd, refusal: { outcome: "deferred", reason: "The code panel is pinned" } }
    if (!follow) return { cmd, refusal: { outcome: "deferred", reason: "Follow agent is off" } }
    const opens = cmd.ops.filter((op): op is OpenOp => op.action === "open")
    const closes = cmd.ops.flatMap((op) => (op.action === "close" ? [op.path] : []))
    if ([...opens.map((op) => op.anchor.path), ...closes].some((path) => deps.isDirty(path)))
      return { cmd, refusal: { outcome: "deferred", reason: "The file has unsaved edits" } }
    const revisions = await Promise.all(opens.map((op) => deps.readRevision(op.anchor.path)))
    const stale = opens.find((op, idx) => revisions[idx] !== op.anchor.revision)
    if (stale)
      return { cmd, refusal: { outcome: "rejected", reason: `${stale.anchor.path} changed since the agent read it` } }
    return { cmd }
  }

  const isReplace = (op: Op) => op.action === "open" && (op.placement ?? "replace") === "replace"

  const apply = (cmd: Cmd, visible: boolean) => {
    const before = deps.layout()
    const opened: string[] = []
    const closed: string[] = []
    cmd.ops.forEach((op) => {
      if (op.action === "restore") return void restore()
      if (op.action === "close") {
        if (before.paths.includes(op.path)) closed.push(op.path)
        return deps.close([op.path])
      }
      if (!visible && isReplace(op)) return
      if (!before.paths.includes(op.anchor.path)) opened.push(op.anchor.path)
      deps.open(op, !!op.focus && !deps.isTyping())
    })
    if (opened.length > 0 || closed.length > 0) stack.push({ before, opened, closed })
    reason = cmd.reason
    shown = cmd.ops.filter((op): op is OpenOp => op.action === "open").at(-1)?.anchor.path ?? shown
    publish()
  }

  const run = async (batch: Cmd[]) => {
    const plans = await batch.reduce<Promise<Plan[]>>(
      async (acc, cmd) => [...(await acc), await plan(cmd)],
      Promise.resolve([]),
    )
    const last = plans.findLastIndex((item) => !item.refusal && item.cmd.ops.some(isReplace))
    plans.forEach((item, idx) => {
      if (item.refusal) return deps.ack({ commandID: item.cmd.commandID, ...item.refusal })
      apply(item.cmd, idx === last || !item.cmd.ops.some(isReplace))
      deps.ack({ commandID: item.cmd.commandID, outcome: "applied" })
    })
  }

  function restore() {
    const entry = stack.pop()
    if (!entry) return false
    const keep = new Set(entry.before.paths)
    deps.close(entry.opened.filter((path) => !keep.has(path) && !deps.isDirty(path)))
    entry.closed.forEach((path) => deps.activate(path))
    if (entry.before.active) deps.activate(entry.before.active)
    reason = undefined
    shown = undefined
    publish()
    return true
  }

  const flush = () => {
    if (timer) clearTimeout(timer)
    timer = undefined
    const batch = queue
    queue = []
    if (batch.length === 0) return running
    running = running.then(() => run(batch))
    return running
  }

  return {
    handle(cmd: CodeviewCommand) {
      queue.push(cmd.data)
      if (timer) clearTimeout(timer)
      timer = setTimeout(() => void flush(), deps.delayMs ?? 150)
    },
    flush,
    restore,
    setFollow(on: boolean) {
      follow = on
      publish()
    },
    setPinned(on: boolean) {
      pinned = on
      publish()
    },
    getState: () => state,
    subscribe(fn: () => void) {
      listeners.add(fn)
      return () => void listeners.delete(fn)
    },
    dispose() {
      if (timer) clearTimeout(timer)
      queue = []
      listeners.clear()
    },
  }
}

export async function fileRevision(text: string) {
  const bytes = new TextEncoder().encode(text)
  const digest = await crypto.subtle.digest("SHA-256", bytes)
  return [...new Uint8Array(digest)]
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("")
    .slice(0, 16)
}
