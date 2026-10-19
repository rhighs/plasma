export type PtySize = { cols: number; rows: number }

export type PtySocket = {
  readyState: number
  send(data: Uint8Array): void
  close(): void
  addEventListener(type: "message", fn: (event: { data: unknown }) => void): void
  addEventListener(type: "error" | "close", fn: () => void): void
}

export type PtyStreamHandlers = {
  output(data: Uint8Array): void
  resize(size: PtySize, checkpoint?: Uint8Array): void
  ready(): void
  controller(on: boolean): void
  exited(): void
  failed(msg: string): void
}

const OPEN = 1

export function interactionFrame(size: PtySize, data?: Uint8Array) {
  const frame = new Uint8Array(5 + (data?.byteLength ?? 0))
  const view = new DataView(frame.buffer)
  frame[0] = data ? 1 : 0
  view.setUint16(1, size.cols)
  view.setUint16(3, size.rows)
  if (data) frame.set(data, 5)
  return frame
}

export function attachPtyStream(
  socket: PtySocket,
  attachmentID: string,
  size: () => PtySize | undefined,
  h: PtyStreamHandlers,
) {
  const pending: Uint8Array[] = []
  let attached = false
  let controller = false
  let restored = false
  let wantsControl = false
  let closed = false
  let exited = false

  const send = (data: Uint8Array) => {
    if (attached && socket.readyState === OPEN) socket.send(data)
  }

  const interact = () => {
    if (!restored) {
      wantsControl = true
      return
    }
    const cur = size()
    if (cur) send(interactionFrame(cur))
  }

  const sendInput = (data: Uint8Array) => {
    if (!restored) {
      pending.push(data)
      return
    }
    const cur = size()
    if (cur) send(interactionFrame(cur, data))
  }

  const fail = (msg: string) => {
    if (closed) return
    h.failed(msg)
  }

  socket.addEventListener("message", (event) => {
    if (closed) return
    if (event.data instanceof ArrayBuffer) return h.output(new Uint8Array(event.data))
    if (typeof event.data !== "string") return
    const msg = parse(event.data)
    if (!msg) return
    if (msg.type === "exited") {
      exited = true
      return h.exited()
    }
    if (msg.type === "resized") return h.resize({ cols: msg.cols, rows: msg.rows }, decode(msg.checkpoint))
    if (msg.type === "replay_complete") {
      restored = true
      h.ready()
      const input = pending.splice(0)
      input.forEach(sendInput)
      if (input.length === 0 && (controller || wantsControl)) interact()
      wantsControl = false
      return
    }
    if (msg.type === "controller_changed") {
      const prev = controller
      controller = msg.attachmentID === attachmentID
      h.controller(controller)
      if (controller && !prev && restored) interact()
      return
    }
    if (msg.type !== "attached") return
    if (msg.inputProtocol !== 1) {
      fail("Persistent terminal server is out of date; restart Supercode")
      socket.close()
      return
    }
    if (msg.size) h.resize(msg.size)
    controller = msg.role === "controller"
    attached = true
    h.controller(controller)
  })
  socket.addEventListener("error", () => fail("Terminal connection failed"))
  socket.addEventListener("close", () => {
    if (!exited) fail("Terminal disconnected")
  })

  return {
    sendInput,
    interact,
    close() {
      closed = true
      socket.close()
    },
  }
}

type ServerMessage =
  | { type: "exited" }
  | { type: "resized"; cols: number; rows: number; checkpoint?: string }
  | { type: "replay_complete" }
  | { type: "controller_changed"; attachmentID?: string }
  | { type: "attached"; inputProtocol?: number; role?: string; size?: PtySize }

function parse(raw: string): ServerMessage | undefined {
  const val: unknown = JSON.parse(raw)
  if (typeof val !== "object" || val === null || !("type" in val)) return undefined
  if (val.type === "exited" || val.type === "replay_complete") return { type: val.type }
  if (val.type === "resized") {
    if (!("cols" in val) || typeof val.cols !== "number" || !("rows" in val) || typeof val.rows !== "number") return
    return {
      type: "resized",
      cols: val.cols,
      rows: val.rows,
      checkpoint: "checkpoint" in val && typeof val.checkpoint === "string" ? val.checkpoint : undefined,
    }
  }
  if (val.type === "controller_changed")
    return {
      type: "controller_changed",
      attachmentID: "attachmentID" in val && typeof val.attachmentID === "string" ? val.attachmentID : undefined,
    }
  if (val.type !== "attached") return undefined
  return {
    type: "attached",
    inputProtocol: "inputProtocol" in val && typeof val.inputProtocol === "number" ? val.inputProtocol : undefined,
    role: "role" in val && typeof val.role === "string" ? val.role : undefined,
    size: sizeOf("info" in val ? val.info : undefined),
  }
}

function sizeOf(info: unknown): PtySize | undefined {
  if (typeof info !== "object" || info === null || !("size" in info)) return undefined
  const size = info.size
  if (typeof size !== "object" || size === null) return undefined
  if (!("cols" in size) || typeof size.cols !== "number" || !("rows" in size) || typeof size.rows !== "number")
    return undefined
  return { cols: size.cols, rows: size.rows }
}

export function decode(b64: string | undefined) {
  if (!b64) return undefined
  return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
}
